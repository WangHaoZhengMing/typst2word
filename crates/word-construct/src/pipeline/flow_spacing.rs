//! Inter-block vertical spacing solver (`flow_spacing`):
//! Resolves semantic `ParagraphStyleIr` fields and read-only `NodeReferenceLayout`
//! (`BlockLayoutSpanIr` + `NextBlockLayoutMeasureIr`) into concrete `ParagraphStyleIr::space_after_pt`
//! and [`crate::document::SolvedNodeLayout`] `before_dxa` / `after_dxa` overrides.

use std::collections::BTreeMap;

use ir::{
    BlockLayoutSpanIr, BlockNode, DocumentIr, NextBlockKindIr, NextBlockLayoutMeasureIr, NodeId,
    NodeReferenceLayout, PageSetupIr, ParagraphStyleIr, TableKindIr,
};

use crate::document::SolvedNodeLayout;
use crate::units::{dxa_to_pt, pt_to_dxa};
use crate::{InterBlockGapAction, NextBlockSpacingContext, WordParagraphConstruct};

/// How a lowered Word block participates in `compatibilityMode=15` vertical margin collapsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockMarginCarrier {
    /// Paragraph-backed (`<w:p>`): adjacent `w:after` / `w:before` margins collapse via `max(after, before)`.
    Paragraph,
    /// Table-backed (`<w:tbl>`): does NOT collapse margins across its boundary; trailing gaps transfer onto
    /// the following block's `w:before` (or a `40 dxa` separator `<w:p>` between consecutive tables).
    TableBacked,
}

/// Unified vertical box metrics for any Word block in inter-block flow spacing.
///
/// Encapsulates Word's intrinsic top and bottom empty vertical air (`ink_top_offset_pt`,
/// `ink_bottom_offset_pt`) relative to Typst's reference layout box plus its [`BlockMarginCarrier`],
/// allowing every adjacent block pair `(A, B)` to share one additive gap formula:
/// `needed_gap_pt(A, B, gap_pt) = (gap_pt - A.ink_bottom_offset_pt - B.ink_top_offset_pt).max(0.0)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WordBlockVerticalBox {
    pub carrier: BlockMarginCarrier,
    /// Intrinsic Word vertical air (`pt`) above the block's first visible ink/cap-height edge.
    pub ink_top_offset_pt: f64,
    /// Intrinsic Word vertical air (`pt`) below the block's last visible baseline/ink edge.
    pub ink_bottom_offset_pt: f64,
}

impl WordBlockVerticalBox {
    /// Derive [`WordBlockVerticalBox`] for a [`BlockNode`] given a surrounding `fallback_font_pt`.
    pub fn for_block(block: &BlockNode, fallback_font_pt: f64) -> Self {
        let fb = fallback_font_pt.max(6.0);
        match block {
            BlockNode::Container(_) => Self {
                carrier: BlockMarginCarrier::TableBacked,
                ink_top_offset_pt: 0.0,
                ink_bottom_offset_pt: 0.0,
            },
            BlockNode::Table(_) => Self {
                carrier: BlockMarginCarrier::TableBacked,
                ink_top_offset_pt: 0.0,
                ink_bottom_offset_pt: 0.0,
            },
            BlockNode::CodeBlock { fill, stroke, .. } if fill.is_some() || stroke.is_some() => {
                Self {
                    carrier: BlockMarginCarrier::TableBacked,
                    ink_top_offset_pt: 0.0,
                    ink_bottom_offset_pt: 0.0,
                }
            }
            BlockNode::HorizontalRule { .. } => Self {
                carrier: BlockMarginCarrier::Paragraph,
                ink_top_offset_pt: 0.0,
                ink_bottom_offset_pt: 0.0,
            },
            BlockNode::ShapeBlock(_) | BlockNode::CetzCanvas(_) | BlockNode::ImageBlock(_) => {
                Self {
                    carrier: BlockMarginCarrier::Paragraph,
                    ink_top_offset_pt: 0.02 * fb,
                    ink_bottom_offset_pt: 0.02 * fb,
                }
            }
            BlockNode::Figure {
                caption,
                caption_pos,
                ..
            } => {
                let ends_with_table =
                    crate::objects::WordBlockObjectKind::classify(block).ends_with_table();
                let starts_with_caption =
                    caption.is_some() && *caption_pos == ir::CaptionPositionIr::Top;
                Self {
                    carrier: if ends_with_table {
                        BlockMarginCarrier::TableBacked
                    } else {
                        BlockMarginCarrier::Paragraph
                    },
                    ink_top_offset_pt: if starts_with_caption { 0.14 * fb } else { 0.0 },
                    ink_bottom_offset_pt: if ends_with_table { 0.0 } else { 0.24 * fb },
                }
            }
            BlockNode::EquationBlock(eq) => {
                let sz = eq.font_size_pt.unwrap_or(fb).max(6.0);
                let carrier = if eq.numbering_text.is_some() {
                    BlockMarginCarrier::TableBacked
                } else {
                    BlockMarginCarrier::Paragraph
                };
                Self {
                    carrier,
                    ink_top_offset_pt: 0.18 * sz,
                    ink_bottom_offset_pt: 0.18 * sz,
                }
            }
            BlockNode::Paragraph { style, .. } => {
                let sz = style.resolved_font_size_pt.unwrap_or(fb).max(6.0);
                Self {
                    carrier: BlockMarginCarrier::Paragraph,
                    ink_top_offset_pt: 0.20 * sz,
                    ink_bottom_offset_pt: 0.18 * sz,
                }
            }
            BlockNode::Heading { content, .. } | BlockNode::Title { content, .. } => {
                let sz = ir::dominant_inline_font_size_pt(content, fb).max(6.0);
                Self {
                    carrier: BlockMarginCarrier::Paragraph,
                    ink_top_offset_pt: 0.20 * sz,
                    ink_bottom_offset_pt: 0.18 * sz,
                }
            }
            _ => Self {
                carrier: BlockMarginCarrier::Paragraph,
                ink_top_offset_pt: 0.20 * fb,
                ink_bottom_offset_pt: 0.18 * fb,
            },
        }
    }

    /// Unified inter-block spacing formula subtracting both blocks' intrinsic Word vertical air.
    #[inline]
    pub fn needed_gap_pt(prev: Self, next: Self, measured_gap_pt: f64) -> f64 {
        (measured_gap_pt - prev.ink_bottom_offset_pt - next.ink_top_offset_pt).max(0.0)
    }
}

/// Active section's vertical content band (`pt`) derived from [`PageSetupIr`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageVerticalBand {
    pub content_top_pt: f64,
    pub content_bottom_pt: f64,
}

impl PageVerticalBand {
    pub fn from_page_setup(ps: &PageSetupIr) -> Self {
        let content_top_pt = ps.margin_top_pt.max(0.0);
        let content_bottom_pt = (ps.height_pt - ps.margin_bottom_pt).max(content_top_pt + 1.0);
        Self {
            content_top_pt,
            content_bottom_pt,
        }
    }

    #[inline]
    pub fn content_height_pt(self) -> f64 {
        (self.content_bottom_pt - self.content_top_pt).max(1.0)
    }
}

/// Resolve a single paragraph's `space_after_pt` from its semantic `StyleChain` properties,
/// optional read-only [`NodeReferenceLayout`], and the active section's [`PageVerticalBand`].
pub fn resolve_paragraph_style_spacing(
    style: &mut ParagraphStyleIr,
    node_layout: Option<&NodeReferenceLayout>,
    page_band: PageVerticalBand,
) {
    let flow = node_layout.and_then(|l| l.flow.as_ref());

    // 0. Explicit-height empty spacer block (`#block(height: H)[ ]`):
    //    Resolve post-spacer gap from either direct `flow.next` or container/list-trailing
    //    `flow.trailing_transitions` so `w:after` covers the measured inter-block separation
    //    (including any adjacent heading `w:before` that Word collapses via `max(after, before)`).
    if style.line_spacing_pt.is_some() && style.resolved_font_size_pt.is_none() {
        let below_pt = style.resolved_par_spacing_pt.take().unwrap_or(0.0);
        let transition = flow.and_then(|f| {
            f.next
                .map(|m| (f.self_span, m))
                .or_else(|| f.trailing_transitions.last().copied())
        });
        if let Some((span_a, measure)) = transition {
            if let (Some((pa, bottom_a)), Some((pb, top_b))) = (
                span_a.end_page_and_bottom_y(),
                measure.span.start_page_and_top_y(),
            ) {
                if pa == pb && top_b >= bottom_a - 1.0 {
                    let post_gap_pt = (top_b - bottom_a - 0.06 * measure.next_font_pt).max(0.0);
                    style.space_after_pt += post_gap_pt;
                } else if pa != pb {
                    style.space_after_pt += below_pt;
                }
            } else {
                style.space_after_pt += below_pt;
            }
        }
        return;
    }

    // 1. Resolve initial paragraph space_after from Typst `par.spacing` & `par.leading`.
    if let (
        Some(base_font_pt),
        Some(default_font_pt),
        Some(par_spacing_pt),
        Some(par_leading_pt),
    ) = (
        style.resolved_font_size_pt,
        style.resolved_default_font_size_pt,
        style.resolved_par_spacing_pt,
        style.resolved_par_leading_pt,
    ) {
        let mut sa = WordParagraphConstruct::solve_initial_space_after_pt(
            style.ends_with_explicit_linebreak,
            base_font_pt,
            default_font_pt,
            par_spacing_pt,
            par_leading_pt,
        );
        let in_multi_block_group_tail = flow.is_some_and(|f| f.in_multi_block_group_tail);
        // Only restore `6.05pt` (`0.55em`) on a multi-block group's tail paragraph when Typst's
        // internal group scope collapsed `par.spacing` down to `par.leading` (`|spacing - leading| < 0.15`),
        // NOT when the user explicitly configured a tight `par(spacing: 0.6em, leading: 0.65em)`.
        if in_multi_block_group_tail && sa < 6.0 && (par_spacing_pt - par_leading_pt).abs() < 0.15 {
            sa = 6.05;
        }
        style.space_after_pt = sa;
    }

    let Some(flow) = flow else {
        if style.pad_bottom_pt > 0.1 {
            style.space_after_pt += style.pad_bottom_pt;
        }
        return;
    };

    // 2. Resolve direct block-to-block gap from `flow.self_span` and `flow.next`.
    if let Some(next) = flow.next {
        let base_font_pt = style.resolved_font_size_pt.unwrap_or(11.0).max(6.0);
        // When a template uses explicit `text(top-edge: ..., bottom-edge: ...)` with
        // `par(leading: 0pt, spacing: 0pt)` (e.g. `12pt` body on a `23.4pt` 1.5x line grid),
        // the `11.4pt` inter-line ink gap is already carried by Word's `w:line`, NOT by `w:after`.
        let eff_leading_pt = style.resolved_par_leading_pt.map(|par_leading_pt| {
            let line_step_gap_pt = node_layout
                .and_then(|l| l.paragraph_lines.as_ref())
                .and_then(|p| p.uniform_baseline_step_pt)
                .map_or(0.0, |step| (step - base_font_pt).max(0.0));
            par_leading_pt.max(line_step_gap_pt)
        });
        let mut solved_explicit_edge_gap = false;
        if let (Some(par_spacing_pt), Some(par_leading_pt), Some(eff_leading_pt)) = (
            style.resolved_par_spacing_pt,
            style.resolved_par_leading_pt,
            eff_leading_pt,
        )
            && (par_spacing_pt - par_leading_pt).abs() < 0.1
            && let (Some((pa, bottom_a)), Some((pb, top_b))) = (
                flow.self_span.end_page_and_bottom_y(),
                next.span.start_page_and_top_y(),
            )
            && pa == pb
            && top_b >= bottom_a
        {
            let gap_pt = top_b - bottom_a;
            if gap_pt > eff_leading_pt + 1.5 && gap_pt <= 48.0 {
                style.space_after_pt = (gap_pt - eff_leading_pt).max(0.0);
                if style.explicit_top_edge_pt.is_some() {
                    solved_explicit_edge_gap = true;
                }
            }
        }
        // Honor negative `#v(...)` between same-page blocks (e.g. `•••` + `#v(-5pt)` + `raw`),
        // where the measured inter-block gap shrinks strictly below a normal `par.leading` gap.
        if let Some(par_leading_pt) = style.resolved_par_leading_pt
            && next.kind != NextBlockKindIr::TightList
            && let (Some((pa, bottom_a)), Some((pb, top_b))) = (
                flow.self_span.end_page_and_bottom_y(),
                next.span.start_page_and_top_y(),
            )
            && pa == pb
        {
            let gap_pt = top_b - bottom_a;
            if gap_pt < par_leading_pt - 1.0 && gap_pt >= -24.0 {
                style.space_after_pt =
                    (style.space_after_pt - (par_leading_pt - gap_pt)).max(0.0);
            }
        }
        if !solved_explicit_edge_gap {
            apply_direct_paragraph_transition(&mut style.space_after_pt, flow.self_span, next);
        }
    }

    // 3. Resolve any additional trailing transitions (e.g. list item sibling gaps or outer block gaps).
    for &(span_a, measure) in &flow.trailing_transitions {
        apply_trailing_transition(&mut style.space_after_pt, span_a, measure, page_band);
    }

    if style.pad_bottom_pt > 0.1 {
        style.space_after_pt += style.pad_bottom_pt;
    }
}

/// Solve inter-block vertical transitions after non-paragraph block containers (`ShapeBlock`,
/// `Container`, `Table`, `Figure`) before containers are lowered to Word `<w:tbl>`s.
///
/// Under Word's `compatibilityMode=15`, adjacent paragraph vertical margins collapse via
/// `max(w:after, w:before)`:
/// - `ShapeBlock` and `Figure` end with a `<w:p>` wrapper, so their full post-gap (including
///   `#v(1em)` and adjacent heading `above` spacing) maps directly to `solved_block_after_dxa`,
///   and is zeroed at page boundaries (`pa != pb`).
/// - `Container` and non-`LayoutGrid` `Table` serialize as `<w:tbl>` (which has no `w:after`),
///   so their post-gap transfers onto the following block's `space_before_pt` / `before_dxa`.
pub fn solve_container_and_figure_flow_spacing(
    blocks: &mut [BlockNode],
    ir: &DocumentIr,
    solved_nodes: &mut BTreeMap<NodeId, SolvedNodeLayout>,
) {
    for idx in 0..blocks.len().saturating_sub(1) {
        let id_a = blocks[idx].node_id();
        if id_a.is_unset() {
            continue;
        }
        let id_b = blocks[idx + 1].node_id();
        let flow_opt = ir.layout(id_a).and_then(|l| l.flow.as_ref());
        let involves_full_bbox_block = matches!(
            blocks[idx],
            BlockNode::Figure { .. } | BlockNode::EquationBlock(_)
        ) || matches!(
            blocks[idx + 1],
            BlockNode::EquationBlock(_) | BlockNode::Table(_)
        );
        let (span_a, span_b, next_font_pt) = if involves_full_bbox_block
            && !id_b.is_unset()
            && let (Some(lay_a), Some(lay_b)) = (ir.layout(id_a), ir.layout(id_b))
        {
            let nf = flow_opt
                .and_then(|f| f.next.map(|n| n.next_font_pt))
                .unwrap_or(11.0)
                .max(6.0);
            (lay_a.span, lay_b.span, nf)
        } else if let Some(flow) = flow_opt
            && let Some(next) = flow.next
        {
            (flow.self_span, next.span, next.next_font_pt.max(6.0))
        } else if !id_b.is_unset()
            && let (Some(lay_a), Some(lay_b)) = (ir.layout(id_a), ir.layout(id_b))
        {
            (lay_a.span, lay_b.span, 11.0)
        } else {
            continue;
        };

        let (Some((pa, bottom_a)), Some((pb, top_b))) = (
            span_a.end_page_and_bottom_y(),
            span_b.start_page_and_top_y(),
        ) else {
            continue;
        };

        if pa != pb {
            if !id_b.is_unset() && matches!(blocks[idx + 1], BlockNode::EquationBlock(_)) {
                solved_nodes.entry(id_b).or_default().before_dxa = Some(0);
            }
            match &blocks[idx] {
                BlockNode::ShapeBlock(_) => {
                    solved_nodes.entry(id_a).or_default().after_dxa = Some(0);
                }
                BlockNode::Figure { .. } => {
                    let ends_with_table =
                        crate::objects::WordBlockObjectKind::classify(&blocks[idx])
                            .ends_with_table();
                    if ends_with_table {
                        if pb == pa + 1 {
                            apply_table_backed_post_gap(
                                id_a,
                                &mut blocks[idx + 1],
                                next_font_pt,
                                solved_nodes,
                            );
                        }
                    } else {
                        solved_nodes.entry(id_a).or_default().after_dxa = Some(0);
                    }
                }
                BlockNode::EquationBlock(eq) => {
                    solved_nodes.entry(id_a).or_default().after_dxa = Some(0);
                    if eq.numbering_text.is_some() && pb == pa + 1 {
                        apply_table_backed_post_gap(
                            id_a,
                            &mut blocks[idx + 1],
                            next_font_pt,
                            solved_nodes,
                        );
                    }
                }
                BlockNode::Container(_) if pb == pa + 1 => {
                    // `<w:tbl>` has 0pt intrinsic bottom margin in Word, whereas Typst still applies
                    // `par.spacing` (~`1.0 * font_size` beyond internal leading) when testing whether
                    // the next block fits on page `pa`; Word suppresses `w:before` after soft breaks.
                    apply_table_backed_post_gap(id_a, &mut blocks[idx + 1], next_font_pt, solved_nodes);
                }
                BlockNode::CodeBlock { fill, stroke, .. }
                    if (fill.is_some() || stroke.is_some()) && pb == pa + 1 =>
                {
                    apply_table_backed_post_gap(id_a, &mut blocks[idx + 1], next_font_pt, solved_nodes);
                }
                BlockNode::Table(t)
                    if (t.kind != TableKindIr::LayoutGrid || is_graphic_object_row(t))
                        && pb == pa + 1 =>
                {
                    apply_table_backed_post_gap(id_a, &mut blocks[idx + 1], next_font_pt, solved_nodes);
                }
                _ => {}
            }
            continue;
        }

        let gap_pt = top_b - bottom_a;
        if !(-2.0..=500.0).contains(&gap_pt) {
            continue;
        }

        let box_a = WordBlockVerticalBox::for_block(&blocks[idx], next_font_pt);
        let box_b = WordBlockVerticalBox::for_block(&blocks[idx + 1], next_font_pt);
        let needed_gap_pt = WordBlockVerticalBox::needed_gap_pt(box_a, box_b, gap_pt);

        // 1. Solve pre-gap onto `blocks[idx + 1]` when `blocks[idx + 1]` is an `EquationBlock`
        //    or `HorizontalRule` (`#line(...)`).
        match &blocks[idx + 1] {
            BlockNode::EquationBlock(eq_b) => {
                let is_numbered_b = eq_b.numbering_text.is_some();
                // For consecutive numbered equation -> equation, table row boundary zeroes bottom air.
                let eff_box_a = if matches!(blocks[idx], BlockNode::EquationBlock(ref eq_a) if eq_a.numbering_text.is_some()) {
                    WordBlockVerticalBox {
                        ink_bottom_offset_pt: 0.0,
                        ..box_a
                    }
                } else {
                    box_a
                };
                let needed_before_pt =
                    WordBlockVerticalBox::needed_gap_pt(eff_box_a, box_b, gap_pt);
                if !is_numbered_b && !id_b.is_unset() {
                    solved_nodes.entry(id_b).or_default().before_dxa =
                        Some(pt_to_dxa(needed_before_pt));
                }
                if let BlockNode::Paragraph { style, .. } = &mut blocks[idx] {
                    if is_numbered_b {
                        style.space_after_pt = needed_before_pt;
                    } else if style.space_after_pt > needed_before_pt {
                        style.space_after_pt = needed_before_pt;
                    }
                }
            }
            BlockNode::HorizontalRule { .. } if !id_b.is_unset() => {
                solved_nodes.entry(id_b).or_default().before_dxa = Some(pt_to_dxa(needed_gap_pt));
            }
            _ => {}
        }

        // 2. Solve post-gap after `blocks[idx]` using its unified `WordBlockVerticalBox` & carrier.
        let is_non_layout_table = match &blocks[idx] {
            BlockNode::Table(t) => {
                t.kind != TableKindIr::LayoutGrid
                    || is_graphic_object_row(t)
                    || matches!(blocks[idx + 1], BlockNode::Table(_) | BlockNode::Container(_))
            }
            _ => true,
        };
        if !is_non_layout_table {
            continue;
        }

        match &blocks[idx] {
            BlockNode::HorizontalRule { .. } => {
                solved_nodes.entry(id_a).or_default().after_dxa = Some(pt_to_dxa(needed_gap_pt));
            }
            BlockNode::Figure { .. } => {
                if box_a.carrier == BlockMarginCarrier::TableBacked {
                    apply_table_backed_post_gap(
                        id_a,
                        &mut blocks[idx + 1],
                        needed_gap_pt,
                        solved_nodes,
                    );
                } else {
                    solved_nodes.entry(id_a).or_default().after_dxa =
                        Some(pt_to_dxa(needed_gap_pt));
                }
            }
            BlockNode::ShapeBlock(_) => {
                let needed_dxa = pt_to_dxa(needed_gap_pt);
                solved_nodes.entry(id_a).or_default().after_dxa = Some(needed_dxa);
                if matches!(blocks[idx + 1], BlockNode::ShapeBlock(_)) && !id_b.is_unset() {
                    solved_nodes.entry(id_b).or_default().before_dxa = Some(needed_dxa);
                }
            }
            BlockNode::EquationBlock(_)
            | BlockNode::Container(_)
            | BlockNode::Table(_) => {
                if box_a.carrier == BlockMarginCarrier::TableBacked {
                    apply_table_backed_post_gap(
                        id_a,
                        &mut blocks[idx + 1],
                        needed_gap_pt,
                        solved_nodes,
                    );
                } else {
                    solved_nodes.entry(id_a).or_default().after_dxa =
                        Some(pt_to_dxa(needed_gap_pt));
                }
            }
            BlockNode::CodeBlock { fill, stroke, .. } if fill.is_some() || stroke.is_some() => {
                apply_table_backed_post_gap(
                    id_a,
                    &mut blocks[idx + 1],
                    needed_gap_pt,
                    solved_nodes,
                );
            }
            _ => {}
        }
    }
}

/// Distance from a line's top to the baseline and from the baseline to its
/// bottom. A fixed line height and a multiple of single spacing have different
/// units and must be resolved before computing either paragraph margin.
#[derive(Clone, Copy)]
struct TextLine {
    size: f64,
    ascent: f64,
    descent: f64,
}

// Word PDF text origins on an exact CJK grid stay at about 82% of
// the pitch for both small and large runs. Share this estimate with
// the inverse calculation for one-line blocks after a page break.
const CJK_EXACT_ASCENT: f64 = 0.82;

impl TextLine {
    fn for_block(
        block: &BlockNode,
        ir: &DocumentIr,
        solved: &BTreeMap<NodeId, SolvedNodeLayout>,
    ) -> Option<Self> {
        use crate::objects::paragraph::{content_has_cjk_chars, line_box_font};

        let node = solved.get(&block.node_id());
        let (content, exact, auto) = match block {
            BlockNode::Paragraph { content, style, .. } if !content.is_empty() => (
                content,
                style.exact_line_height_pt,
                node.and_then(|s| s.paragraph_line).map(|p| p.line_dxa),
            ),
            BlockNode::Heading {
                level,
                numbering,
                content,
                align,
                hanging_indent_pt,
                ..
            } => {
                let exact = node.and_then(|s| s.heading_exact_line_dxa).map(dxa_to_pt);
                let auto = exact.is_none().then(|| {
                    crate::objects::heading::HeadingConstruct::solve_with_metrics(
                        *level,
                        numbering.as_deref(),
                        content,
                        *align,
                        *hanging_indent_pt,
                        false,
                        false,
                        &ir.font_metrics,
                    )
                    .line_dxa
                });
                (content, exact, auto)
            }
            _ => return None,
        };
        let (family, size) = line_box_font(content, &ir.font_metrics);
        let resolver = crate::FontMetricsResolver::new(&ir.font_metrics);
        let cjk = content_has_cjk_chars(content);
        let (height, ascent) = if let Some(height) = exact {
            let ascent = if cjk {
                CJK_EXACT_ASCENT * height
            } else {
                height - size * resolver.exact_line_descent_ratio(family, false, false)
            };
            (height, ascent)
        } else {
            let (ascent, _, height) =
                resolver.word_line_ascent_descent_total_pt(family, size, cjk, auto?);
            (height, ascent)
        };
        let ascent = ascent.clamp(0.0, height.max(0.0));
        let mut line = Self {
            size,
            ascent,
            descent: height - ascent,
        };
        // Word places a paragraph border and its padding outside the line
        // box, in addition to the collapsed paragraph margins.
        if let BlockNode::Heading {
            box_style: Some(bs),
            ..
        } = block
        {
            let edge = |stroke: &Option<ir::StrokeIr>, inset: f64| {
                let space = inset.round().clamp(0.0, 31.0);
                match stroke {
                    Some(s) => space + f64::from(crate::pt_to_eighth_pt(s.thickness_pt)) / 8.0,
                    None if bs.fill.is_some() && space > 0.0 => space + 0.25,
                    None => 0.0,
                }
            };
            line.ascent += edge(&bs.borders.top, bs.inset.top);
            line.descent += edge(&bs.borders.bottom, bs.inset.bottom);
        }
        Some(line)
    }
}

/// A flattened inner block can have padding even when its outer frame has
/// none. At a paragraph split Word needs this clearance on the cell itself:
/// paragraph spacing only takes effect after the final line on a later page.
pub(crate) fn split_frame_bottom_inset(
    frame: &ir::ContainerIr,
    ir: &DocumentIr,
    solved: &BTreeMap<NodeId, SolvedNodeLayout>,
) -> Option<f64> {
    let outer = ir.layout(frame.id)?;
    let border = frame.style.borders.bottom.as_ref().map_or(0.0, |s| {
        f64::from(crate::pt_to_eighth_pt(s.thickness_pt)) / 8.0
    });
    frame
        .body
        .iter()
        .filter_map(|block| {
            let BlockNode::Paragraph { id, style, .. } = block else {
                return None;
            };
            let layout = ir.layout(*id)?;
            let lines = layout.paragraph_lines?;
            let pitch = lines.uniform_baseline_step_pt?;
            let [first, .., last] = layout.fragments.as_slice() else {
                return None;
            };
            if first.page_idx >= last.page_idx
                || style.exact_line_height_pt.is_none()
                || lines.line_count < 2
                || lines.has_tall_inline_object
                || pitch <= 0.0
            {
                return None;
            }
            let edge = outer
                .fragments
                .iter()
                .find(|f| f.page_idx == first.page_idx)?;
            // Recover the last baseline of the first fragment from its grid.
            // This avoids guessing the font descent from ink bounds or scripts.
            let start = lines.first_baseline_y_pt;
            let steps = ((first.bottom_y_pt() - start) / pitch).floor();
            let clearance = edge.bottom_y_pt() - (start + steps * pitch);
            if steps < 0.0 || !(0.0..pitch).contains(&clearance) {
                return None;
            }
            let line = TextLine::for_block(block, ir, solved)?;
            Some((clearance - line.descent - border).max(0.0))
        })
        .reduce(f64::min)
}

/// Restore a fixed-height text block's internal top and bottom air after
/// flattening. Only use a measured single line that fits without clipping.
fn solve_fixed_block(
    block: &mut BlockNode,
    ir: &DocumentIr,
    solved: &BTreeMap<NodeId, SolvedNodeLayout>,
    after_page_break: bool,
) {
    let BlockNode::Paragraph { id, style, .. } = block else {
        return;
    };
    let Some(height) = style.explicit_block_height_pt else {
        return;
    };
    let Some(layout) = ir.layout(*id) else { return };
    let (Some(lines), Some(flow)) = (layout.paragraph_lines, &layout.flow) else {
        return;
    };
    let BlockLayoutSpanIr::SinglePage { top_y_pt, .. } = flow.self_span else {
        return;
    };
    if lines.line_count != 1 || lines.has_tall_inline_object {
        return;
    }
    let Some(line) = TextLine::for_block(block, ir, solved) else {
        return;
    };
    let room = height - line.ascent - line.descent;
    if room > 0.0
        && let BlockNode::Paragraph { style, content, .. } = block
    {
        // The measured baseline already includes the block's own inset, which
        // flattening may also have propagated to the paragraph as padding.
        let baseline = lines.first_baseline_y_pt - top_y_pt;
        let before = (baseline - line.ascent).clamp(0.0, room);
        let outside = (style.space_after_pt - style.pad_bottom_pt).max(0.0);
        if after_page_break && before > 0.0 {
            // Word suppresses w:before on w:pageBreakBefore paragraphs. Put
            // the internal top padding in the line itself in this case.
            let target = if crate::paragraph::content_has_cjk_chars(content) {
                baseline / CJK_EXACT_ASCENT
            } else {
                let (family, size) = crate::paragraph::line_box_font(content, &ir.font_metrics);
                let resolver = crate::FontMetricsResolver::new(&ir.font_metrics);
                baseline + size * resolver.exact_line_descent_ratio(family, false, false)
            };
            let pitch = target.clamp(line.ascent + line.descent, height);
            style.exact_line_height_pt = Some(pitch);
            style.space_before_pt = 0.0;
            style.space_after_pt = outside + height - pitch;
        } else {
            style.space_before_pt = style.space_before_pt.max(before);
            style.space_after_pt = outside + (room - style.space_before_pt).max(0.0);
        }
    }
}

/// Keep a first-line correction local to this section's first paragraph.
/// A leading explicit spacer stays intact. Negative paragraph margins cannot
/// be written in Word, but a following measured gap can absorb the remainder.
pub(crate) fn solve_section_start_spacing(
    blocks: &mut [BlockNode],
    ir: &DocumentIr,
    solved: &BTreeMap<NodeId, SolvedNodeLayout>,
    page: PageVerticalBand,
) {
    let mut top = page.content_top_pt;
    for block in blocks {
        let BlockNode::Paragraph {
            id, content, style, ..
        } = block
        else {
            break;
        };
        if content.is_empty()
            && style.resolved_font_size_pt.is_none()
            && let Some(height) = style.line_spacing_pt
        {
            top += height + style.space_before_pt + style.space_after_pt;
            continue;
        }
        if style.explicit_top_edge_pt.is_none() || style.explicit_block_height_pt.is_some() {
            break;
        }
        let Some(lines) = ir.layout(*id).and_then(|l| l.paragraph_lines) else {
            break;
        };
        if lines.has_tall_inline_object {
            break;
        }
        let Some(line) = TextLine::for_block(block, ir, solved) else {
            break;
        };
        let gap = lines.first_baseline_y_pt - top - line.ascent;
        if gap.abs() <= line.size
            && let BlockNode::Paragraph { style, .. } = block
        {
            style.space_before_pt = gap.max(0.0);
            if style.space_after_pt > 0.0 {
                style.space_after_pt = (style.space_after_pt + gap.min(0.0)).max(0.0);
            }
        }
        break;
    }
}

/// Solve measured heading and paragraph transitions once the surrounding
/// container has chosen each paragraph's final automatic or fixed pitch.
pub fn solve_heading_flow_spacing(
    blocks: &mut [BlockNode],
    ir: &DocumentIr,
    solved_nodes: &mut BTreeMap<NodeId, SolvedNodeLayout>,
) {
    let mut page_break = false;
    for block in blocks.iter_mut() {
        let after_page_break = page_break;
        page_break = matches!(block, BlockNode::PageBreak);
        let BlockNode::Heading { id, content, .. } = block else {
            solve_fixed_block(block, ir, solved_nodes, after_page_break);
            continue;
        };
        let id = *id;
        let Some(layout) = ir.layout(id) else {
            continue;
        };
        let Some(lines) = layout.paragraph_lines else {
            continue;
        };
        if id.is_unset() || lines.has_tall_inline_object {
            continue;
        }
        if lines.line_count > 1
            && let Some(step) = lines.uniform_baseline_step_pt
            && step >= 1.2 * crate::paragraph::line_box_font(content, &ir.font_metrics).1
        {
            solved_nodes.entry(id).or_default().heading_exact_line_dxa = Some(pt_to_dxa(step));
        }
        // Frame lowering measured the distance to the first text span.
        // Convert that distance into a margin above Word's actual line box.
        if let Some(node) = solved_nodes.get(&id)
            && node.flow_frame_heading
            && let Some(before) = node.before_dxa
            && let Some((_, top)) = layout.span.start_page_and_top_y()
            && let Some(line) = TextLine::for_block(block, ir, solved_nodes)
        {
            let gap = dxa_to_pt(before) + lines.first_baseline_y_pt - top - line.ascent;
            solved_nodes.entry(id).or_default().before_dxa = Some(pt_to_dxa(gap.max(0.0)));
        }
    }

    for idx in 0..blocks.len().saturating_sub(1) {
        let a_is_heading = matches!(blocks[idx], BlockNode::Heading { .. });
        let b_is_heading = matches!(blocks[idx + 1], BlockNode::Heading { .. });
        // The list wrapper has no text baseline. A heading followed by a
        // list shares a transition with the first item's actual paragraph.
        let first_item = match &blocks[idx + 1] {
            BlockNode::Enum { items, .. } => items.first().and_then(|i| i.blocks.first()),
            BlockNode::List { items, .. } => items.first().and_then(|i| i.blocks.first()),
            _ => None,
        }
        .filter(|item| {
            matches!(item, BlockNode::Paragraph { .. })
                && (a_is_heading
                    || matches!(&blocks[idx], BlockNode::Paragraph { style, .. }
                    if style.sticky && style.align == ir::HAlignIr::Center))
                && ir
                    .layout(item.node_id())
                    .is_some_and(|l| l.paragraph_lines.is_some())
        });
        let next = first_item.unwrap_or(&blocks[idx + 1]);
        if !a_is_heading && !b_is_heading && first_item.is_none() {
            let explicit = |block: &BlockNode| {
                matches!(block,
                    BlockNode::Paragraph { style, .. }
                    if style.explicit_top_edge_pt.is_some() && style.explicit_block_height_pt.is_none()
                )
            };
            // Preserve ordinary paragraph joins and container padding. The
            // measured transition replaces only an existing positive gap.
            if !explicit(&blocks[idx])
                || !explicit(&blocks[idx + 1])
                || !matches!(&blocks[idx], BlockNode::Paragraph { style, .. }
                    if style.space_after_pt > 0.0 && style.pad_bottom_pt == 0.0)
            {
                continue;
            }
        }

        let id_a = blocks[idx].node_id();
        let id_b = next.node_id();
        if id_a.is_unset() || id_b.is_unset() {
            continue;
        }
        let (Some(lay_a), Some(lay_b)) = (ir.layout(id_a), ir.layout(id_b)) else {
            continue;
        };
        let (Some((pa, bottom_a)), Some((pb, top_b))) = (
            lay_a.span.end_page_and_bottom_y(),
            lay_b.span.start_page_and_top_y(),
        ) else {
            continue;
        };
        if pa != pb {
            continue;
        }
        let span_gap_pt = top_b - bottom_a;
        if !(-4.0..=150.0).contains(&span_gap_pt) {
            continue;
        }

        let metrics_a = TextLine::for_block(&blocks[idx], ir, solved_nodes);
        let metrics_b = TextLine::for_block(next, ir, solved_nodes);

        let needed_pt = if let (Some(a), Some(b)) = (metrics_a, metrics_b)
            && let (Some(pl_a), Some(pl_b)) = (
                lay_a.paragraph_lines.as_ref(),
                lay_b.paragraph_lines.as_ref(),
            )
            && pl_b.first_baseline_y_pt > pl_a.last_baseline_y_pt
            && !pl_a.has_tall_inline_object
            && !pl_b.has_tall_inline_object
        {
            (pl_b.first_baseline_y_pt - pl_a.last_baseline_y_pt - a.descent - b.ascent)
                .clamp(0.0, 150.0)
        } else if first_item.is_some() || (!a_is_heading && !b_is_heading) {
            continue;
        } else {
            let ink_bottom_a = match metrics_a {
                Some(a) => (a.descent - 0.20 * a.size).max(0.0),
                None => WordBlockVerticalBox::for_block(&blocks[idx], 11.0).ink_bottom_offset_pt,
            };
            let ink_top_b = match metrics_b {
                Some(b) => (b.ascent - 0.80 * b.size).max(0.0),
                None => WordBlockVerticalBox::for_block(&blocks[idx + 1], 11.0).ink_top_offset_pt,
            };
            (span_gap_pt - ink_bottom_a - ink_top_b).clamp(0.0, 150.0)
        };

        let needed_dxa = pt_to_dxa(needed_pt);
        if first_item.is_some() {
            // Tight-list cell rendering may trim the preceding paragraph's
            // trailing space. Give the measured gap one owner on the list.
            solved_nodes.entry(id_b).or_default().before_dxa = Some(needed_dxa);
            if let BlockNode::Paragraph { style, .. } = &mut blocks[idx] {
                style.space_after_pt = 0.0;
            } else {
                solved_nodes.entry(id_a).or_default().after_dxa = Some(0);
            }
            continue;
        }

        match (a_is_heading, b_is_heading) {
            (true, true) => {
                // Heading -> Heading: place the exact target margin on H_a's `w:after` and zero
                // H_b's `w:before` so `max(after_a, before_b) == needed_dxa` (both growing and shrinking).
                solved_nodes.entry(id_a).or_default().after_dxa = Some(needed_dxa);
                solved_nodes.entry(id_b).or_default().before_dxa = Some(0);
            }
            (false, true) => {
                solved_nodes.entry(id_b).or_default().before_dxa = Some(needed_dxa);
                if let BlockNode::Paragraph { style, .. } = &mut blocks[idx]
                    && style.space_after_pt > needed_pt
                {
                    style.space_after_pt = needed_pt;
                }
            }
            (true, false) => {
                solved_nodes.entry(id_a).or_default().after_dxa = Some(needed_dxa);
                if let BlockNode::Paragraph { style, .. } = &mut blocks[idx + 1] {
                    style.space_before_pt = style.space_before_pt.min(needed_pt);
                }
            }
            (false, false) => {
                if let BlockNode::Paragraph { style, .. } = &mut blocks[idx] {
                    style.space_after_pt = needed_pt;
                }
            }
        }
    }
    for end in 0..blocks.len() {
        if let Some(extent) = ir
            .layout(blocks[end].node_id())
            .and_then(|l| l.fixed_text_block)
            && let Some(start) = blocks[..=end]
                .iter()
                .rposition(|b| b.node_id() == extent.first)
        {
            let _ = solve_fixed_text_group(
                &mut blocks[start..=end],
                extent.height_pt,
                ir,
                solved_nodes,
            );
        }
    }
}

/// Keep the original paragraphs and headings. Reserve only the unused space
/// above the first line and below the last line of a measured, single-page
/// wrapper. Existing adjacent paragraph gaps may already include that space.
fn solve_fixed_text_group(
    blocks: &mut [BlockNode],
    height: f64,
    ir: &DocumentIr,
    solved: &mut BTreeMap<NodeId, SolvedNodeLayout>,
) -> Option<()> {
    let first = blocks.first()?;
    let last = blocks.last()?;
    let layout = ir.layout(last.node_id())?;
    let BlockLayoutSpanIr::SinglePage {
        page_idx,
        top_y_pt,
        bottom_y_pt,
        ..
    } = layout.flow.as_ref()?.self_span
    else {
        return None;
    };
    if (bottom_y_pt - top_y_pt - height).abs() > 0.1 {
        return None;
    }
    for b in blocks.iter() {
        let layout = ir.layout(b.node_id())?;
        if !matches!(layout.span, BlockLayoutSpanIr::SinglePage { page_idx: p, .. } if p == page_idx)
            || layout.paragraph_lines?.has_tall_inline_object
        {
            return None;
        }
    }
    let above = ir
        .layout(first.node_id())?
        .paragraph_lines?
        .first_baseline_y_pt
        - top_y_pt
        - TextLine::for_block(first, ir, solved)?.ascent;
    let below = bottom_y_pt
        - layout.paragraph_lines?.last_baseline_y_pt
        - TextLine::for_block(last, ir, solved)?.descent;
    if above + below < 0.0 || above.max(below) > height {
        return None;
    }
    for (i, before, gap) in [(0, true, above), (blocks.len() - 1, false, below)] {
        match &mut blocks[i] {
            BlockNode::Heading { id, .. } => {
                let node = solved.entry(*id).or_default();
                let margin = if before {
                    &mut node.before_dxa
                } else {
                    &mut node.after_dxa
                };
                *margin = Some(margin.unwrap_or(0).max(pt_to_dxa(gap)));
            }
            BlockNode::Paragraph { style, .. } => {
                let margin = if before {
                    &mut style.space_before_pt
                } else {
                    &mut style.space_after_pt
                };
                *margin = margin.max(gap);
            }
            _ => {}
        }
    }
    Some(())
}

/// Solve inter-item `w:before` spacing inside `BlockNode::Enum` / `BlockNode::List` whenever an
/// item ends with a `<w:tbl>` (e.g. a `#choice` option grid) and the following item starts with
/// a `Paragraph` on the same page.
///
/// Word `<w:tbl>` blocks carry zero trailing `w:after`, so both Typst's `enum.spacing` and any
/// explicit `#v(...)` placed after the trailing grid must transfer onto the next item's `w:before`.
/// Using the next paragraph's `first_baseline_y_pt` (rather than ink `top_y_pt`) keeps the gap
/// exact even when line 1 of the next item contains a tall inline fraction (`x^2/a^2`) that
/// protrudes upward into the inter-item whitespace in Typst.
pub fn solve_list_inter_item_spacing(
    blocks: &[BlockNode],
    ir: &DocumentIr,
    solved_nodes: &mut BTreeMap<NodeId, SolvedNodeLayout>,
) {
    let resolver = crate::font_metrics::FontMetricsResolver::new(&ir.font_metrics);
    let mut solve_pair = |prev_blocks: &[BlockNode], next_blocks: &[BlockNode]| {
        let Some(BlockNode::Table(tbl)) = prev_blocks.last() else {
            return;
        };
        let Some(BlockNode::Paragraph {
            id: id_b,
            content,
            style,
            ..
        }) = next_blocks.first()
        else {
            return;
        };
        if tbl.id.is_unset() || id_b.is_unset() {
            return;
        }
        let (Some(lay_a), Some(lay_b)) = (ir.layout(tbl.id), ir.layout(*id_b)) else {
            return;
        };
        let (Some((pa, bottom_a)), Some((pb, top_b))) = (
            lay_a.span.end_page_and_bottom_y(),
            lay_b.span.start_page_and_top_y(),
        ) else {
            return;
        };
        if pa != pb {
            return;
        }
        let sz_pt = style
            .resolved_font_size_pt
            .unwrap_or_else(|| ir::dominant_inline_font_size_pt(content, 11.0))
            .max(6.0);
        let has_cjk = crate::objects::paragraph::content_has_cjk_chars(content);
        let dom_font = content.iter().find_map(|inl| match inl {
            ir::InlineNode::Text(r) if !r.text.trim().is_empty() => r.font_family.as_deref(),
            _ => None,
        });
        let w_line_240 = crate::objects::paragraph::compute_line_spacing_dxa_with_metrics(
            content,
            style.line_spacing_pt,
            &ir.font_metrics,
            lay_b.paragraph_lines.as_ref(),
        );
        let (base_ascent_pt, _, _) =
            resolver.word_line_ascent_descent_total_pt(dom_font, sz_pt, has_cjk, w_line_240);

        let needed_before_pt = if let Some(pl) = lay_b.paragraph_lines.as_ref()
            && pl.first_baseline_y_pt > bottom_a
        {
            let has_line1_frac = content.iter().any(|inl| match inl {
                ir::InlineNode::EquationInline(eq) => {
                    crate::objects::equation::analyze_math_slice(&eq.body, eq.is_block)
                        .max_fraction_depth
                        > 0
                }
                _ => false,
            });
            let eff_ascent_pt = if has_line1_frac {
                base_ascent_pt + sz_pt * 0.22
            } else {
                base_ascent_pt
            };
            (pl.first_baseline_y_pt - bottom_a - eff_ascent_pt).clamp(0.0, 120.0)
        } else if top_b >= bottom_a - 2.0 {
            let box_a = WordBlockVerticalBox::for_block(&BlockNode::Table(tbl.clone()), sz_pt);
            let box_b = WordBlockVerticalBox::for_block(next_blocks.first().unwrap(), sz_pt);
            WordBlockVerticalBox::needed_gap_pt(box_a, box_b, top_b - bottom_a).clamp(0.0, 120.0)
        } else {
            return;
        };

        solved_nodes.entry(*id_b).or_default().before_dxa = Some(pt_to_dxa(needed_before_pt));
    };

    for block in blocks {
        match block {
            BlockNode::Enum { items, .. } => {
                for pair in items.windows(2) {
                    solve_pair(&pair[0].blocks, &pair[1].blocks);
                }
            }
            BlockNode::List { items, .. } => {
                for pair in items.windows(2) {
                    solve_pair(&pair[0].blocks, &pair[1].blocks);
                }
            }
            _ => {}
        }
    }
}

/// Whether a block lowers to a Word paragraph wrapping a single inline drawing (no text line box).
fn is_graphic_block(block: &BlockNode) -> bool {
    matches!(
        block,
        BlockNode::ShapeBlock(_) | BlockNode::CetzCanvas(_) | BlockNode::ImageBlock(_)
    )
}

/// Whether a `LayoutGrid` table is a single horizontal row of graphic objects (e.g. lowered
/// `#stack(dir: ltr, rect, ellipse, polygon)`), whose trailing gap must be solved like any other
/// `<w:tbl>`-backed block because no cell paragraph carries a Typst `par.spacing`.
fn is_graphic_object_row(t: &ir::TableIr) -> bool {
    t.kind == TableKindIr::LayoutGrid
        && t.rows.len() == 1
        && t.rows[0]
            .cells
            .iter()
            .all(|c| !c.blocks.is_empty() && c.blocks.iter().all(is_graphic_block))
}

fn apply_table_backed_post_gap(
    prev_table_id: NodeId,
    next_block: &mut BlockNode,
    needed_before_pt: f64,
    solved_nodes: &mut BTreeMap<NodeId, SolvedNodeLayout>,
) {
    let needed_dxa = pt_to_dxa(needed_before_pt);
    match next_block {
        BlockNode::Paragraph { style, .. } => {
            style.space_before_pt = style.space_before_pt.max(needed_before_pt);
        }
        BlockNode::Container(_) | BlockNode::Table(_) => {
            // Between two `<w:tbl>` blocks, `docx-writer` emits a `2pt` (`40 dxa`) exact separator `<w:p>`;
            // store `(needed_dxa - 40)` as its `w:after`.
            solved_nodes.entry(prev_table_id).or_default().after_dxa = Some((needed_dxa - 40).max(0));
        }
        BlockNode::CodeBlock { fill, stroke, .. } if fill.is_some() || stroke.is_some() => {
            solved_nodes.entry(prev_table_id).or_default().after_dxa = Some((needed_dxa - 40).max(0));
        }
        other => {
            let next_id = other.node_id();
            if !next_id.is_unset() {
                let slot = &mut solved_nodes.entry(next_id).or_default().before_dxa;
                *slot = Some(slot.unwrap_or(0).max(needed_dxa));
            }
        }
    }
}

fn apply_direct_paragraph_transition(
    space_after_pt: &mut f64,
    span_a: BlockLayoutSpanIr,
    next: NextBlockLayoutMeasureIr,
) {
    let (Some((page_a, bottom_a)), Some((page_b, top_b))) = (
        span_a.end_page_and_bottom_y(),
        next.span.start_page_and_top_y(),
    ) else {
        return;
    };

    if page_a != page_b || top_b < bottom_a - 2.0 {
        return;
    }

    let gap_pt = top_b - bottom_a;
    let ctx = match next.kind {
        NextBlockKindIr::TightList => NextBlockSpacingContext::TightList,
        NextBlockKindIr::Paragraph => NextBlockSpacingContext::Paragraph,
        _ => NextBlockSpacingContext::Other,
    };
    match WordParagraphConstruct::solve_inter_block_gap_with_bounds(
        gap_pt,
        next.prev_font_pt,
        next.next_font_pt,
        ctx,
        48.0,
        500.0,
    ) {
        InterBlockGapAction::ZeroSpaceAfter => *space_after_pt = 0.0,
        InterBlockGapAction::SetExactSpaceAfter(target_pt) => *space_after_pt = target_pt,
        InterBlockGapAction::AddExtraSpaceAfter(extra_pt) => *space_after_pt += extra_pt,
        InterBlockGapAction::KeepDefault => {}
    }
}

/// Resolve adjacent-paragraph font-size transition spacing inside `word-construct` so `docx-writer`
/// never mutates paragraph `space_after_pt` during OpenXML serialization.
pub fn resolve_adjacent_paragraph_spacing(blocks: &mut [BlockNode]) {
    for idx in 0..blocks.len().saturating_sub(1) {
        let (left, right) = blocks.split_at_mut(idx + 1);
        if let BlockNode::Paragraph { content, style, .. } = &mut left[idx] {
            *style = crate::objects::paragraph::ParagraphConstruct::solve_adjacent_paragraph_style(
                content,
                style,
                right.first(),
            );
        }
    }
}

fn apply_trailing_transition(
    space_after_pt: &mut f64,
    span_a: BlockLayoutSpanIr,
    measure: NextBlockLayoutMeasureIr,
    page_band: PageVerticalBand,
) {
    let (Some((pa, bottom_a)), Some((pb, top_b))) = (
        span_a.end_page_and_bottom_y(),
        measure.span.start_page_and_top_y(),
    ) else {
        return;
    };

    let content_top = page_band.content_top_pt;
    let content_bottom = page_band.content_bottom_pt;
    let content_h = page_band.content_height_pt();
    let max_gap_pt = (content_h * 0.75).max(120.0);

    if let NextBlockKindIr::ListItemSibling {
        list_level,
        active_columns,
        prev_item_block_count,
        next_item_starts_with_paragraph,
    } = measure.kind
    {
        if pa == pb && top_b >= bottom_a - 2.0 {
            let gap_pt = top_b - bottom_a;
            if gap_pt > 48.0 && gap_pt < max_gap_pt {
                *space_after_pt += (gap_pt - 10.0).max(0.0);
            }
        } else if pb == pa + 1
            && list_level == 0
            && active_columns <= 1
            && prev_item_block_count <= 2
            && next_item_starts_with_paragraph
        {
            let effective_bottom =
                (content_bottom - measure.prev_font_pt.max(11.0)).max(content_top);
            if bottom_a > content_top + 24.0 && bottom_a < effective_bottom - 100.0 {
                let gap_pt = (effective_bottom - bottom_a) + (top_b - content_top).max(0.0);
                if gap_pt > 60.0 && gap_pt < max_gap_pt {
                    *space_after_pt += (gap_pt - 15.0).max(0.0);
                }
            }
        }
        return;
    }

    if pa == pb && top_b >= bottom_a - 2.0 {
        let gap_pt = top_b - bottom_a;
        let is_tight_list = measure.kind == NextBlockKindIr::TightList && gap_pt <= 10.0;
        let is_display_par = measure.kind == NextBlockKindIr::Paragraph
            && (measure.prev_font_pt >= 15.0 || measure.next_font_pt >= 15.0)
            && gap_pt > 10.0
            && gap_pt < 60.0;
        if !is_tight_list && !is_display_par && gap_pt > 48.0 && gap_pt < max_gap_pt {
            *space_after_pt += (gap_pt - 12.0).max(0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ir::{FlowMeasureIr, NodeReferenceLayout};

    fn measured_paragraph(doc: &mut DocumentIr, baseline: f64, size: f64) -> BlockNode {
        let id = NodeId(doc.reference_layout.len() as u32 + 1);
        let span = BlockLayoutSpanIr::SinglePage {
            page_idx: 0,
            top_y_pt: baseline - 0.8 * size,
            bottom_y_pt: baseline + 0.2 * size,
            x_pt: 0.0,
        };
        doc.reference_layout.insert(
            id,
            NodeReferenceLayout {
                span,
                flow: Some(FlowMeasureIr {
                    self_span: span,
                    ..Default::default()
                }),
                paragraph_lines: Some(ir::ParagraphLineMetricsIr {
                    line_count: 1,
                    first_baseline_y_pt: baseline,
                    last_baseline_y_pt: baseline,
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        BlockNode::Paragraph {
            id,
            content: vec![ir::InlineNode::Text(ir::TextRunIr {
                text: "标题".to_owned(),
                font_family: Some("SimSun".into()),
                font_size_pt: Some(size),
                ..Default::default()
            })],
            style: ParagraphStyleIr {
                resolved_font_size_pt: Some(size),
                explicit_top_edge_pt: Some(0.88 * size),
                space_after_pt: 0.0,
                ..Default::default()
            },
            bookmark: None,
        }
    }

    #[test]
    fn split_cell_reserves_only_the_clearance_outside_the_last_line_box() {
        let mut doc = DocumentIr::default();
        let mut body = measured_paragraph(&mut doc, 100.0, 12.0);
        if let BlockNode::Paragraph { style, .. } = &mut body {
            style.exact_line_height_pt = Some(20.0);
        }
        let mut frame = ir::ContainerIr {
            id: NodeId(20),
            style: Default::default(),
            body: vec![body],
            width_pt: None,
            height_pt: None,
            explicit_height_pt: None,
            trailing_space_fr: None,
            align: ir::HAlignIr::Left,
            left_indent_pt: 0.0,
            breakable: true,
            sticky: false,
        };
        frame.style.borders.bottom = Some(ir::StrokeIr::default());
        let id = frame.body[0].node_id();
        let fragment = |page_idx, top_y_pt, height_pt| ir::LayoutFragmentIr {
            page_idx,
            top_y_pt,
            height_pt,
            ..Default::default()
        };
        doc.push_layout_fragment(frame.id, fragment(0, 60.0, 68.0));
        doc.push_layout_fragment(frame.id, fragment(1, 60.0, 45.0));
        let lines = doc.layout_mut(id).paragraph_lines.as_mut().unwrap();
        lines.line_count = 3;
        lines.uniform_baseline_step_pt = Some(20.0);
        lines.last_baseline_y_pt = 78.0;
        doc.push_layout_fragment(id, fragment(0, 90.0, 34.0));
        let solved = BTreeMap::new();
        assert_eq!(split_frame_bottom_inset(&frame, &doc, &solved), None);
        doc.push_layout_fragment(id, fragment(1, 65.0, 16.0));
        // The last baseline on page one is 120pt. Of the remaining 8pt,
        // 3.6pt is in the exact line and 1pt in the bottom border.
        let gap = split_frame_bottom_inset(&frame, &doc, &solved).unwrap();
        assert!((gap - 3.4).abs() < 0.01);
    }

    #[test]
    fn centered_title_uses_first_item_baseline_for_the_gap_before_a_tight_list() {
        let mut doc = DocumentIr::default();
        let mut title = measured_paragraph(&mut doc, 93.08, 16.0);
        let mut first = measured_paragraph(&mut doc, 120.56, 12.0);
        let first_id = first.node_id();
        if let BlockNode::Paragraph { style, .. } = &mut title {
            style.sticky = true;
            style.align = ir::HAlignIr::Center;
            style.exact_line_height_pt = Some(23.4);
            style.space_after_pt = 0.5;
        }
        if let BlockNode::Paragraph { style, .. } = &mut first {
            style.exact_line_height_pt = Some(23.4);
        }
        doc.blocks = vec![
            title,
            BlockNode::Enum {
                id: NodeId(9),
                tight: true,
                level: 0,
                indent_pt: 0.0,
                hanging_pt: 0.0,
                spacing_pt: Some(0.0),
                items: vec![ir::EnumItemIr {
                    number: Some(1),
                    marker_text: "1.".into(),
                    marker_runs: Vec::new(),
                    marker_align: ir::HAlignIr::Left,
                    marker_offset_pt: 0.0,
                    blocks: vec![first],
                }],
            },
        ];
        let word = crate::WordDocument::from_ir(&doc);
        assert_eq!(
            word.solved_before_dxa(first_id),
            Some(pt_to_dxa(27.48 - 23.4))
        );
        let BlockNode::Paragraph { style, .. } = &word.blocks[0] else {
            unreachable!()
        };
        assert_eq!(style.space_after_pt, 0.0);

        // A continuation on the next page does not imply a same-page gap.
        let layout = doc.layout_mut(first_id);
        if let BlockLayoutSpanIr::SinglePage { page_idx, .. } = &mut layout.span {
            *page_idx = 1;
        }
        let word = crate::WordDocument::from_ir(&doc);
        assert_eq!(word.solved_before_dxa(first_id), None);
    }

    #[test]
    fn leading_spacer_and_baseline_gaps_survive_single_line_title_normalization() {
        let mut doc = DocumentIr::default();
        doc.page_setup.margin_top_pt = 72.0;
        let spacer = BlockNode::Paragraph {
            id: NodeId(10),
            content: Vec::new(),
            style: ParagraphStyleIr {
                line_spacing_pt: Some(37.0),
                space_after_pt: 0.0,
                ..Default::default()
            },
            bookmark: None,
        };
        let mut first = measured_paragraph(&mut doc, 123.08, 16.0);
        let mut second = measured_paragraph(&mut doc, 182.24, 18.0);
        let mut third = measured_paragraph(&mut doc, 225.12, 14.0);
        if let BlockNode::Paragraph { style, .. } = &mut first {
            style.space_after_pt = 30.0;
        }
        if let BlockNode::Paragraph { style, .. } = &mut second {
            style.space_after_pt = 17.0;
        }
        if let BlockNode::Paragraph { style, .. } = &mut third {
            style.exact_line_height_pt = Some(25.0);
        }
        doc.blocks = vec![spacer, first, second, third];
        let word = crate::WordDocument::from_ir(&doc);
        let style = |i: usize| match &word.blocks[i] {
            BlockNode::Paragraph { style, .. } => style,
            _ => unreachable!(),
        };
        assert_eq!(style(0).line_spacing_pt, Some(37.0));
        assert_eq!(style(0).space_after_pt, 0.0);
        let y = 72.0 + 37.0 + 16.0 * 1.3 + style(1).space_after_pt;
        let second_line = TextLine::for_block(&word.blocks[2], &doc, &word.solved_nodes).unwrap();
        assert!((y + second_line.ascent - 182.24).abs() < 0.05);
        let y = y + 18.0 * 1.3 + style(2).space_after_pt;
        assert!((y + 25.0 * 0.82 - 225.12).abs() < 0.05);
    }

    #[test]
    fn fixed_block_reserves_height_and_does_not_add_its_inset_twice() {
        let mut doc = DocumentIr::default();
        let mut para = measured_paragraph(&mut doc, 98.0, 16.0);
        if let BlockNode::Paragraph { style, .. } = &mut para {
            style.explicit_block_height_pt = Some(40.0);
            style.space_before_pt = 3.0;
            style.pad_bottom_pt = 3.0;
        }
        let layout = doc.reference_layout.get_mut(&para.node_id()).unwrap();
        layout.flow.as_mut().unwrap().self_span = BlockLayoutSpanIr::SinglePage {
            page_idx: 0,
            top_y_pt: 72.0,
            bottom_y_pt: 112.0,
            x_pt: 0.0,
        };
        doc.blocks = vec![para];
        let word = crate::WordDocument::from_ir(&doc);
        let BlockNode::Paragraph { style, .. } = &word.blocks[0] else {
            unreachable!()
        };
        let line = TextLine::for_block(&word.blocks[0], &doc, &word.solved_nodes).unwrap();
        assert!((style.space_before_pt + line.ascent - 26.0).abs() < 0.05);
        let used = style.space_before_pt + 16.0 * 1.3 + style.space_after_pt;
        assert!((used - 40.0).abs() < 0.05);

        doc.blocks.insert(0, BlockNode::PageBreak);
        let word = crate::WordDocument::from_ir(&doc);
        let BlockNode::Paragraph { style, .. } = &word.blocks[1] else {
            unreachable!()
        };
        assert_eq!(style.space_before_pt, 0.0);
        let pitch = style.exact_line_height_pt.unwrap();
        assert!((pitch + style.space_after_pt - 40.0).abs() < 0.05);
        assert!((pitch * CJK_EXACT_ASCENT - 26.0).abs() < 0.05);
    }

    #[test]
    fn multiline_heading_uses_measured_pitch_unless_it_has_tall_inline_objects() {
        let mut doc = DocumentIr::default();
        let BlockNode::Paragraph { id, content, .. } = measured_paragraph(&mut doc, 92.0, 14.0)
        else {
            unreachable!()
        };
        let mut decoration = ir::ContainerStyleIr::default();
        decoration.inset.bottom = 2.0;
        decoration.borders.bottom = Some(ir::StrokeIr::default());
        doc.blocks.push(BlockNode::Heading {
            id,
            content,
            level: 1,
            numbering: None,
            numbering_runs: Vec::new(),
            align: ir::HAlignIr::Left,
            left_indent_pt: 0.0,
            hanging_indent_pt: 0.0,
            box_style: Some(decoration),
            bookmark: None,
        });
        let mut body = measured_paragraph(&mut doc, 143.0, 12.0);
        if let BlockNode::Paragraph { style, .. } = &mut body {
            style.exact_line_height_pt = Some(23.4);
            style.space_before_pt = 7.0;
        }
        doc.blocks.push(body);
        for tall in [false, true] {
            let layout = doc.reference_layout.get_mut(&id).unwrap();
            let lines = layout.paragraph_lines.as_mut().unwrap();
            lines.line_count = 2;
            lines.last_baseline_y_pt = 113.0;
            lines.uniform_baseline_step_pt = Some(21.0);
            lines.has_tall_inline_object = tall;
            let word = crate::WordDocument::from_ir(&doc);
            assert_eq!(
                word.node(id).and_then(|n| n.heading_exact_line_dxa),
                (!tall).then_some(420)
            );
            if !tall {
                let BlockNode::Paragraph { style, .. } = &word.blocks[1] else {
                    unreachable!()
                };
                let gap = dxa_to_pt(word.solved_after_dxa(id).unwrap()).max(style.space_before_pt);
                // Heading descent, border + padding, collapsed margins and body ascent.
                let step = 21.0 * 0.18 + 3.0 + gap + 23.4 * 0.82;
                assert!((step - 30.0).abs() < 0.05);
            }
        }
    }

    #[test]
    fn cross_page_list_gap_uses_actual_page_setup_dimensions() {
        let small_page = PageSetupIr {
            width_pt: 419.53,
            height_pt: 595.28, // A5
            margin_top_pt: 40.0,
            margin_bottom_pt: 40.0,
            ..Default::default()
        };
        let band = PageVerticalBand::from_page_setup(&small_page);
        let span_a = BlockLayoutSpanIr::SinglePage {
            page_idx: 0,
            top_y_pt: 250.0,
            bottom_y_pt: 300.0,
            x_pt: 40.0,
        };
        let span_b = BlockLayoutSpanIr::SinglePage {
            page_idx: 1,
            top_y_pt: 45.0,
            bottom_y_pt: 60.0,
            x_pt: 40.0,
        };
        let layout = NodeReferenceLayout {
            flow: Some(FlowMeasureIr {
                self_span: span_a,
                next: None,
                trailing_transitions: vec![(
                    span_a,
                    NextBlockLayoutMeasureIr {
                        span: span_b,
                        kind: NextBlockKindIr::ListItemSibling {
                            list_level: 0,
                            active_columns: 1,
                            prev_item_block_count: 1,
                            next_item_starts_with_paragraph: true,
                        },
                        prev_font_pt: 11.0,
                        next_font_pt: 11.0,
                    },
                )],
                in_multi_block_group_tail: false,
            }),
            ..Default::default()
        };

        let mut style = ParagraphStyleIr {
            space_after_pt: 0.0,
            ..Default::default()
        };
        resolve_paragraph_style_spacing(&mut style, Some(&layout), band);
        // effective_bottom = (595.28 - 40.0) - 11.0 = 544.28
        // gap_pt = (544.28 - 300.0) + (45.0 - 40.0) = 249.28 => + (249.28 - 15.0) = 234.28
        assert!(
            (style.space_after_pt - 234.28).abs() < 0.05,
            "expected ~234.28pt on A5 page, got {}",
            style.space_after_pt
        );
    }

    #[test]
    fn heading_spacing_override_calibrates_solved_after_and_before_dxa() {
        use crate::WordDocument;
        use ir::{FlowMeasureIr, HAlignIr, InlineNode, ParagraphStyleIr, TextRunIr};

        let mut doc = DocumentIr::default();
        let prev_id = NodeId(10);
        let h1_id = NodeId(11);
        let next_id = NodeId(12);

        let prev_span = BlockLayoutSpanIr::SinglePage {
            page_idx: 0,
            top_y_pt: 50.0,
            bottom_y_pt: 62.0,
            x_pt: 70.0,
        };
        let h1_span = BlockLayoutSpanIr::SinglePage {
            page_idx: 0,
            top_y_pt: 92.0,
            bottom_y_pt: 108.0,
            x_pt: 70.0,
        };
        let next_span = BlockLayoutSpanIr::SinglePage {
            page_idx: 0,
            top_y_pt: 138.0,
            bottom_y_pt: 150.0,
            x_pt: 70.0,
        };

        doc.reference_layout.insert(
            prev_id,
            NodeReferenceLayout {
                span: prev_span,
                flow: Some(FlowMeasureIr {
                    self_span: prev_span,
                    next: Some(NextBlockLayoutMeasureIr {
                        span: h1_span,
                        kind: NextBlockKindIr::HeadingFollowedByParagraph,
                        prev_font_pt: 11.0,
                        next_font_pt: 16.0,
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        doc.reference_layout.insert(
            h1_id,
            NodeReferenceLayout {
                span: h1_span,
                flow: Some(FlowMeasureIr {
                    self_span: h1_span,
                    next: Some(NextBlockLayoutMeasureIr {
                        span: next_span,
                        kind: NextBlockKindIr::Paragraph,
                        prev_font_pt: 16.0,
                        next_font_pt: 11.0,
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        doc.reference_layout.insert(
            next_id,
            NodeReferenceLayout {
                span: next_span,
                flow: Some(FlowMeasureIr {
                    self_span: next_span,
                    ..Default::default()
                }),
                ..Default::default()
            },
        );

        let mk_para = |id: NodeId, text: &str| BlockNode::Paragraph {
            id,
            content: vec![InlineNode::Text(TextRunIr {
                text: text.to_string(),
                font_size_pt: Some(11.0),
                ..Default::default()
            })],
            style: ParagraphStyleIr {
                resolved_font_size_pt: Some(11.0),
                ..Default::default()
            },
            bookmark: None,
        };

        doc.blocks = vec![
            mk_para(prev_id, "Preceding paragraph"),
            BlockNode::Heading {
                id: h1_id,
                level: 1,
                numbering: None,
                numbering_runs: Vec::new(),
                content: vec![InlineNode::Text(TextRunIr {
                    text: "Chapter 1".to_string(),
                    font_size_pt: Some(16.0),
                    ..Default::default()
                })],
                bookmark: None,
                align: HAlignIr::Left,
                left_indent_pt: 0.0,
                hanging_indent_pt: 0.0,
                box_style: None,
            },
            mk_para(next_id, "Body paragraph"),
        ];

        let word_doc = WordDocument::from_ir(&doc);
        let after_dxa = word_doc
            .solved_after_dxa(h1_id)
            .expect("expected solved_after_dxa for 30pt heading spacing");
        let before_dxa = word_doc
            .solved_before_dxa(h1_id)
            .expect("expected solved_before_dxa for 30pt heading spacing");
        assert!(
            after_dxa >= 240,
            "expected solved_after_dxa >= 240, got {after_dxa}"
        );
        assert!(
            before_dxa >= 240,
            "expected solved_before_dxa >= 240, got {before_dxa}"
        );
    }

    #[test]
    fn consecutive_layout_grids_preserve_inter_table_vertical_gap() {
        use crate::WordDocument;
        use ir::{BordersIr, FlowMeasureIr, HAlignIr, SidesPtIr, VAlignIr};

        let mut doc = DocumentIr::default();
        doc.page_setup = PageSetupIr {
            width_pt: 595.3,
            height_pt: 841.9,
            margin_top_pt: 72.0,
            margin_bottom_pt: 72.0,
            margin_left_pt: 72.0,
            margin_right_pt: 72.0,
            ..Default::default()
        };
        let t1_id = NodeId(1);
        let t2_id = NodeId(2);
        let mk_grid = |id: NodeId| {
            BlockNode::Table(ir::TableIr {
                id,
                kind: TableKindIr::LayoutGrid,
                cols: vec![ir::TableColTrackIr::Fixed { width_pt: 200.0 }],
                row_heights_pt: vec![20.0],
                header_rows: 0,
                footer_rows: 0,
                rows: vec![ir::TableRowIr {
                    height_pt: None,
                    is_header: false,
                    is_footer: false,
                    cells: vec![ir::TableCellIr {
                        x: 0,
                        y: 0,
                        colspan: 1,
                        rowspan: 1,
                        fill: None,
                        borders: BordersIr::default(),
                        inset: SidesPtIr::default(),
                        halign: HAlignIr::Left,
                        valign: VAlignIr::Top,
                        is_header_cell: false,
                        blocks: Vec::new(),
                    }],
                }],
                align: HAlignIr::Center,
                left_indent_pt: 0.0,
                summary: None,
            })
        };

        let span1 = BlockLayoutSpanIr::SinglePage {
            page_idx: 0,
            top_y_pt: 100.0,
            bottom_y_pt: 120.0,
            x_pt: 72.0,
        };
        doc.reference_layout.insert(
            t1_id,
            NodeReferenceLayout {
                span: span1,
                flow: Some(FlowMeasureIr {
                    self_span: span1,
                    next: Some(NextBlockLayoutMeasureIr {
                        kind: NextBlockKindIr::Other,
                        span: BlockLayoutSpanIr::SinglePage {
                            page_idx: 0,
                            top_y_pt: 220.0,
                            bottom_y_pt: 320.0,
                            x_pt: 72.0,
                        },
                        prev_font_pt: 12.0,
                        next_font_pt: 12.0,
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        doc.blocks = vec![mk_grid(t1_id), mk_grid(t2_id)];

        let word_doc = WordDocument::from_ir(&doc);
        let after_dxa = word_doc
            .solved_after_dxa(t1_id)
            .expect("expected solved_after_dxa for 100pt gap between LayoutGrids");
        assert!(
            after_dxa >= 1900 && after_dxa <= 2000,
            "expected after_dxa near 1960 (100pt - 2pt), got {after_dxa}"
        );
    }

    #[test]
    fn explicit_text_edge_body_paragraphs_do_not_double_count_space_after() {
        let mut style = ParagraphStyleIr {
            resolved_font_size_pt: Some(12.0),
            resolved_default_font_size_pt: Some(12.0),
            resolved_par_spacing_pt: Some(0.0),
            resolved_par_leading_pt: Some(0.0),
            explicit_top_edge_pt: Some(16.8),
            line_spacing_pt: Some(0.0),
            ..Default::default()
        };
        let self_span = BlockLayoutSpanIr::SinglePage {
            page_idx: 0,
            top_y_pt: 100.0,
            bottom_y_pt: 112.0,
            x_pt: 90.0,
        };
        let next_span = BlockLayoutSpanIr::SinglePage {
            page_idx: 0,
            top_y_pt: 123.4,
            bottom_y_pt: 135.4,
            x_pt: 90.0,
        };
        let node_layout = NodeReferenceLayout {
            span: self_span,
            paragraph_lines: Some(ir::ParagraphLineMetricsIr {
                line_count: 2,
                first_baseline_y_pt: 86.2,
                last_baseline_y_pt: 109.6,
                uniform_baseline_step_pt: Some(23.4),
                has_tall_inline_object: false,
            }),
            flow: Some(FlowMeasureIr {
                self_span,
                next: Some(NextBlockLayoutMeasureIr {
                    kind: NextBlockKindIr::Paragraph,
                    span: next_span,
                    prev_font_pt: 12.0,
                    next_font_pt: 12.0,
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        resolve_paragraph_style_spacing(
            &mut style,
            Some(&node_layout),
            PageVerticalBand {
                content_top_pt: 70.9,
                content_bottom_pt: 771.0,
            },
        );
        assert!(
            style.space_after_pt.abs() < 0.05,
            "11.4pt ink gap on a 23.4pt explicit-edge line grid must stay in w:line, not w:after (got {}pt)",
            style.space_after_pt
        );
    }

    #[test]
    fn empty_exact_spacer_does_not_synthesize_adjacent_font_size_space_after() {
        let spacer_style = ParagraphStyleIr {
            line_spacing_pt: Some(62.77),
            space_before_pt: 0.0,
            space_after_pt: 0.0,
            resolved_font_size_pt: None,
            ..Default::default()
        };
        let next_para = BlockNode::Paragraph {
            id: NodeId(2),
            content: vec![ir::InlineNode::Text(ir::TextRunIr {
                text: "目录".to_string(),
                font_size_pt: Some(14.0),
                ..Default::default()
            })],
            style: ParagraphStyleIr::default(),
            bookmark: None,
        };
        let solved = crate::objects::paragraph::ParagraphConstruct::solve_adjacent_paragraph_style(
            &[],
            &spacer_style,
            Some(&next_para),
        );
        assert!(
            solved.space_after_pt.abs() < 0.01,
            "empty exact-height spacer must keep space_after_pt=0, got {}pt",
            solved.space_after_pt
        );
    }

    #[test]
    fn bidirectional_heading_flow_spacing_solves_h1_h2_and_shrinks_para_to_h2() {
        use crate::WordDocument;
        use ir::HAlignIr;

        let mut doc = DocumentIr::default();
        doc.page_setup = PageSetupIr {
            width_pt: 595.3,
            height_pt: 841.9,
            margin_top_pt: 70.9,
            margin_bottom_pt: 70.9,
            margin_left_pt: 90.7,
            margin_right_pt: 70.9,
            ..Default::default()
        };

        let h1_id = NodeId(1);
        let h2_id = NodeId(2);
        let p_id = NodeId(3);
        let h2_next_id = NodeId(4);

        let mk_run = |text: &str, font: &str, size: f64| {
            vec![ir::InlineNode::Text(ir::TextRunIr {
                text: text.to_string(),
                font_family: Some(font.to_string()),
                font_size_pt: Some(size),
                ..Default::default()
            })]
        };

        doc.blocks = vec![
            BlockNode::Heading {
                id: h1_id,
                level: 1,
                numbering: None,
                numbering_runs: Vec::new(),
                content: mk_run("1 引言", "SimHei", 15.0),
                align: HAlignIr::Left,
                left_indent_pt: 0.0,
                hanging_indent_pt: 0.0,
                box_style: None,
                bookmark: None,
            },
            BlockNode::Heading {
                id: h2_id,
                level: 2,
                numbering: None,
                numbering_runs: Vec::new(),
                content: mk_run("1.1 背景", "SimHei", 14.0),
                align: HAlignIr::Left,
                left_indent_pt: 0.0,
                hanging_indent_pt: 0.0,
                box_style: None,
                bookmark: None,
            },
            BlockNode::Paragraph {
                id: p_id,
                content: mk_run("正文段落。", "SimSun", 12.0),
                style: ParagraphStyleIr {
                    resolved_font_size_pt: Some(12.0),
                    resolved_default_font_size_pt: Some(12.0),
                    resolved_par_spacing_pt: Some(0.0),
                    resolved_par_leading_pt: Some(0.0),
                    explicit_top_edge_pt: Some(16.8),
                    line_spacing_pt: Some(0.0),
                    ..Default::default()
                },
                bookmark: None,
            },
            BlockNode::Heading {
                id: h2_next_id,
                level: 2,
                numbering: None,
                numbering_runs: Vec::new(),
                content: mk_run("1.2 内容", "SimHei", 14.0),
                align: HAlignIr::Left,
                left_indent_pt: 0.0,
                hanging_indent_pt: 0.0,
                box_style: None,
                bookmark: None,
            },
        ];

        // Typst baselines: H1=123.1, H2=159.0 (dy=35.9), P=185.6 (dy=26.6), H2_next=209.0 (dy=23.4)
        let add_lay = |doc: &mut DocumentIr, id: NodeId, top: f64, bot: f64, base: f64, step: f64| {
            let span = BlockLayoutSpanIr::SinglePage {
                page_idx: 0,
                top_y_pt: top,
                bottom_y_pt: bot,
                x_pt: 90.7,
            };
            doc.reference_layout.insert(
                id,
                NodeReferenceLayout {
                    span,
                    paragraph_lines: Some(ir::ParagraphLineMetricsIr {
                        line_count: 1,
                        first_baseline_y_pt: base,
                        last_baseline_y_pt: base,
                        uniform_baseline_step_pt: Some(step),
                        has_tall_inline_object: false,
                    }),
                    ..Default::default()
                },
            );
        };
        add_lay(&mut doc, h1_id, 108.1, 123.1, 123.1, 29.8);
        add_lay(&mut doc, h2_id, 145.0, 159.0, 159.0, 25.0);
        add_lay(&mut doc, p_id, 173.6, 185.6, 185.6, 23.4);
        add_lay(&mut doc, h2_next_id, 195.0, 209.0, 209.0, 25.0);

        let word_doc = WordDocument::from_ir(&doc);
        // Heading -> Heading zeroes H2's `before_dxa` and places the exact solved gap on H1's `after_dxa`.
        assert_eq!(word_doc.solved_before_dxa(h2_id), Some(0));
        let h1_after = word_doc.solved_after_dxa(h1_id).unwrap_or(-1);
        assert!(
            (200..=340).contains(&h1_after),
            "expected compact solved H1->H2 after_dxa (~305 dxa), got {h1_after}"
        );
        // Paragraph -> H2 with tight 23.4pt baseline step must shrink H2's default 12pt (240 dxa) before_dxa to ~0.
        let h2_next_before = word_doc.solved_before_dxa(h2_next_id).unwrap_or(999);
        assert!(
            h2_next_before <= 40,
            "expected Paragraph->H2 before_dxa to shrink near 0dxa, got {h2_next_before}"
        );
    }

    #[test]
    fn explicit_text_edge_semantic_table_cell_preserves_vertical_inset() {
        let role = crate::TableCellRole::SemanticTable {
            has_list: false,
            has_explicit_text_edge: true,
        };
        let margins = crate::WordCellMarginsDxa::solve(1.0, 1.0, 3.0, 3.0, role);
        assert_eq!(margins.top_dxa, 20);
        assert_eq!(margins.bottom_dxa, 20);
    }

    #[test]
    fn figure_top_caption_table_transfers_post_gap_without_clobbering_caption_after() {
        use crate::WordDocument;
        use ir::{BordersIr, CaptionPositionIr, HAlignIr, SidesPtIr, VAlignIr};

        let mut doc = DocumentIr::default();
        doc.page_setup = PageSetupIr {
            width_pt: 595.3,
            height_pt: 841.9,
            margin_top_pt: 70.9,
            margin_bottom_pt: 70.9,
            margin_left_pt: 90.7,
            margin_right_pt: 70.9,
            ..Default::default()
        };
        let fig_id = NodeId(10);
        let tbl_id = NodeId(11);
        let next_p_id = NodeId(12);

        let tbl = BlockNode::Table(ir::TableIr {
            id: tbl_id,
            kind: TableKindIr::SemanticTable,
            cols: vec![ir::TableColTrackIr::Fixed { width_pt: 200.0 }],
            row_heights_pt: vec![17.8],
            header_rows: 1,
            footer_rows: 0,
            rows: vec![ir::TableRowIr {
                height_pt: None,
                is_header: true,
                is_footer: false,
                cells: vec![ir::TableCellIr {
                    x: 0,
                    y: 0,
                    colspan: 1,
                    rowspan: 1,
                    fill: None,
                    borders: BordersIr::default(),
                    inset: SidesPtIr {
                        top: 1.0,
                        right: 1.0,
                        bottom: 1.0,
                        left: 1.0,
                    },
                    halign: HAlignIr::Center,
                    valign: VAlignIr::Center,
                    is_header_cell: true,
                    blocks: Vec::new(),
                }],
            }],
            align: HAlignIr::Center,
            left_indent_pt: 0.0,
            summary: None,
        });

        doc.blocks = vec![
            BlockNode::Figure {
                id: fig_id,
                kind: ir::FigureKindIr::Table,
                body: vec![tbl],
                caption: Some(vec![ir::InlineNode::Text(ir::TextRunIr {
                    text: "表 1-1 测试表".to_string(),
                    font_size_pt: Some(10.5),
                    ..Default::default()
                })]),
                caption_pos: CaptionPositionIr::Top,
                bookmark: None,
            },
            BlockNode::Paragraph {
                id: next_p_id,
                content: vec![ir::InlineNode::Text(ir::TextRunIr {
                    text: "表后正文。".to_string(),
                    font_size_pt: Some(12.0),
                    ..Default::default()
                })],
                style: ParagraphStyleIr::default(),
                bookmark: None,
            },
        ];

        doc.reference_layout.insert(
            fig_id,
            NodeReferenceLayout {
                span: BlockLayoutSpanIr::SinglePage {
                    page_idx: 0,
                    top_y_pt: 200.0,
                    bottom_y_pt: 338.0,
                    x_pt: 90.7,
                },
                ..Default::default()
            },
        );
        doc.reference_layout.insert(
            next_p_id,
            NodeReferenceLayout {
                span: BlockLayoutSpanIr::SinglePage {
                    page_idx: 0,
                    top_y_pt: 356.0,
                    bottom_y_pt: 368.0,
                    x_pt: 90.7,
                },
                ..Default::default()
            },
        );

        let word_doc = WordDocument::from_ir(&doc);
        // Post-table gap must transfer onto the following paragraph's `space_before_pt`, leaving `fig_id`'s top caption `after_dxa` unset.
        assert_eq!(word_doc.solved_after_dxa(fig_id), None);
        let next_before_pt = match &word_doc.blocks[1] {
            BlockNode::Paragraph { style, .. } => style.space_before_pt,
            other => panic!("expected following paragraph, got {other:?}"),
        };
        assert!(
            (8.0..=20.0).contains(&next_before_pt),
            "expected post-table gap transferred to next paragraph space_before_pt, got {next_before_pt}"
        );
    }
}
