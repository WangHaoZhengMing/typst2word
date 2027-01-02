//! Map reference breaks to Word spacing. No new hard breaks, no flattened objects.
use std::borrow::Cow;
use std::ops::Range;

use super::measure::MeasuredParagraph;
use super::punctuation;
use super::{
    HAlignIr, InlineNode, ParagraphConstruct, ParagraphStyleIr, has_flush_right_horizontal_space,
    pt_to_dxa,
};
use crate::FontMetricsResolver;
use crate::{FirstFitBreaker, InlineToken, KinsokuSet, KnuthPlassBreaker, LineBreakPolicy};

/// Original non-text object or a text slice with its final tracking boundary.
#[derive(Debug, Clone)]
pub enum ParagraphInlineConstruct<'a> {
    Passthrough(&'a InlineNode),
    Text {
        run: Cow<'a, ir::TextRunIr>,
        char_spacing_dxa: Option<i32>,
        trim_tracking: bool,
    },
}

#[derive(Default)]
pub struct InlineLayout<'a> {
    pub counts: &'a [usize],
    pub origins: &'a [Option<ir::LineOriginsIr>],
    pub fonts: Option<FontMetricsResolver<'a>>,
    pub auto_space: bool,
}

pub struct ParagraphInlines<'a> {
    pub items: Vec<ParagraphInlineConstruct<'a>>,
    /// Measured gaps already include CJK/Latin spacing on every mapped line.
    pub disable_auto_space: bool,
    pub extra_right_dxa: i64,
}

/// Inputs for the remaining line-fit pass after matching individual origins.
struct LineFit<'a> {
    available: f64,
    auto_space: bool,
    use_reference: bool,
    fonts: Option<FontMetricsResolver<'a>>,
    correction: Option<f64>,
}

struct LineWidths {
    body: f64,
    first_indent: f64,
    hanging: f64,
}

impl LineWidths {
    fn new(style: &ParagraphStyleIr, width_dxa: i64) -> Self {
        let body = width_dxa - pt_to_dxa(style.left_indent_pt) - pt_to_dxa(style.right_indent_pt);
        Self {
            body: body.max(200) as f64 / 20.0,
            first_indent: pt_to_dxa(style.first_line_indent_pt).max(0) as f64 / 20.0,
            hanging: pt_to_dxa(style.hanging_indent_pt).max(0) as f64 / 20.0,
        }
    }

    fn at(&self, index: usize) -> f64 {
        self.body
            - if index == 0 {
                self.first_indent
            } else {
                self.hanging
            }
    }
}

impl ParagraphConstruct {
    pub fn solve_inlines<'a>(
        content: &'a [InlineNode],
        style: &ParagraphStyleIr,
        content_width_dxa: i64,
    ) -> Option<Vec<ParagraphInlineConstruct<'a>>> {
        Self::solve_inlines_with_layout(content, style, content_width_dxa, InlineLayout::default())
            .map(|plan| plan.items)
    }

    pub fn solve_inlines_with_layout<'a>(
        content: &'a [InlineNode],
        style: &ParagraphStyleIr,
        content_width_dxa: i64,
        layout: InlineLayout<'_>,
    ) -> Option<ParagraphInlines<'a>> {
        let justified = style.align == HAlignIr::Justify;
        if (!justified && (style.align != HAlignIr::Left || layout.origins.is_empty()))
            || has_flush_right_horizontal_space(content, content_width_dxa)
        {
            return None;
        }
        let LineBreakPolicy::KnuthPlass {
            hyph_cost,
            runt_cost,
            consecutive_dash_cost,
            max_cost,
            min_ratio,
        } = LineBreakPolicy::from_typst_linebreaks(style.linebreaks, true)
        else {
            return None;
        };
        let widths = LineWidths::new(style, content_width_dxa);
        let measured = MeasuredParagraph::measure_with_fonts(
            content,
            style.resolved_font_size_pt.unwrap_or(11.0),
            layout.fonts,
        )?;
        let kinsoku = KinsokuSet::default();
        let reference = measured.reference_lines(layout.counts);
        if !justified && reference.is_none() {
            return None;
        }
        let use_reference = reference.is_some();
        let lines = reference.or_else(|| {
            let breaker = KnuthPlassBreaker {
                hyph_cost,
                runt_cost,
                consecutive_dash_cost,
                max_cost,
                min_ratio,
            };
            measured.predicted_lines(&widths, &breaker, &kinsoku)
        })?;
        // Word's automatic spacing is a paragraph setting. Never switch it
        // off after mapping only part of a mixed-script paragraph.
        let origins = if use_reference && layout.origins.len() == lines.len() {
            lines
                .iter()
                .zip(layout.origins)
                .map(|(line, source)| measured.map_origins(line.clone(), source.as_ref()?))
                .collect::<Option<Vec<_>>>()
        } else {
            None
        };
        if !justified && origins.is_none() {
            return None;
        }
        let disable_auto_space = layout.auto_space
            && origins.is_some()
            && measured
                .tokens
                .iter()
                .any(|t| t.text.chars().any(|c| c.is_ascii_alphanumeric()));
        let auto_space = layout.auto_space && !disable_auto_space;
        let extra_right_dxa = origins.as_ref().filter(|_| justified).map_or(0, |rows| {
            pt_to_dxa(measured.short_column_inset(rows, widths.at(0), widths.at(1)))
        });

        let mut offsets = vec![0; measured.chars];
        for (index, line) in lines.iter().enumerate() {
            let correction = origins
                .as_ref()
                .map(|rows| measured.align_origins(&rows[index], layout.fonts, &mut offsets));
            if !justified {
                continue;
            }
            measured.compensate_line(
                line.clone(),
                lines.get(index + 1),
                LineFit {
                    available: widths.at(index) - extra_right_dxa as f64 / 20.0,
                    auto_space,
                    use_reference,
                    fonts: layout.fonts,
                    correction,
                },
                &mut offsets,
            );
        }
        (disable_auto_space || extra_right_dxa != 0 || offsets.iter().any(|&v| v != 0)).then(|| {
            ParagraphInlines {
                items: split_runs(content, &offsets),
                disable_auto_space,
                extra_right_dxa,
            }
        })
    }
}

impl MeasuredParagraph {
    /// Reject the entire mapping if a break falls inside a token or if the text
    /// changed during normalization. Non-text objects remain indivisible.
    fn reference_lines(&self, counts: &[usize]) -> Option<Vec<Range<usize>>> {
        if counts.is_empty()
            || counts.contains(&0)
            || self.tokens.iter().any(InlineToken::is_mandatory_break)
        {
            return None;
        }
        let mut lines = Vec::with_capacity(counts.len());
        let mut start = 0;
        let mut chars = 0;
        for (i, pos) in self.positions.iter().enumerate() {
            let expected = *counts.get(lines.len())?;
            if chars == expected
                && lines.len() + 1 < counts.len()
                && (pos.baseline_chars > 0 || self.tokens[i].is_whitespace())
            {
                lines.push(start..i);
                start = i;
                chars = 0;
            }
            if i == start && self.tokens[i].is_whitespace() {
                start += 1;
            }
            chars += pos.baseline_chars;
        }
        if lines.len() + 1 != counts.len() || chars != *counts.last()? {
            return None;
        }
        lines.push(start..self.tokens.len());
        Some(lines)
    }

    fn predicted_lines(
        &self,
        widths: &LineWidths,
        kp: &KnuthPlassBreaker,
        kinsoku: &KinsokuSet,
    ) -> Option<Vec<Range<usize>>> {
        let greedy = FirstFitBreaker.break_tokens_with_indents(
            &self.tokens,
            widths.body,
            widths.first_indent,
            widths.hanging,
            true,
            kinsoku,
        );
        let optimal = kp.break_tokens_with_indents(
            &self.tokens,
            widths.body,
            widths.first_indent,
            widths.hanging,
            true,
            kinsoku,
        );
        if greedy.len() == optimal.len()
            && greedy
                .iter()
                .zip(&optimal)
                .all(|(a, b)| a.visible_text() == b.visible_text())
        {
            return None;
        }
        let mut ranges = Vec::with_capacity(optimal.len());
        let mut at = 0;
        for line in optimal {
            while self
                .tokens
                .get(at)
                .is_some_and(|t| t.is_whitespace() || t.is_mandatory_break())
            {
                at += 1;
            }
            let start = at;
            for token in line.tokens {
                if self.tokens.get(at)?.text != token.text {
                    return None;
                }
                at += 1;
            }
            ranges.push(start..at);
        }
        Some(ranges)
    }

    fn compensate_line(
        &self,
        line: Range<usize>,
        next: Option<&Range<usize>>,
        fit: LineFit<'_>,
        offsets: &mut [i32],
    ) {
        let LineFit {
            available,
            auto_space,
            use_reference,
            fonts,
            correction,
        } = fit;
        let tokens = &self.tokens[line.clone()];
        let width = word_width(tokens, auto_space) + correction.unwrap_or_default();
        if width > available - 0.05 {
            let mut targets = self.shrink_targets(line.clone(), fonts, offsets);
            // Shrinking trailing punctuation leaves every visible origin intact.
            if correction.is_some()
                && let Some(last) = line.clone().next_back()
            {
                let end = self.positions[last].start;
                if targets.last().is_some_and(|(i, _)| *i == end) {
                    targets.drain(..targets.len() - 1);
                }
            }
            let capacity = targets.iter().map(|(_, pt)| *pt).sum::<f64>();
            let needed = width - available + 0.25;
            let shrink = needed.min(capacity);
            distribute_weighted_dxa(&targets, -(shrink * 20.0).ceil() as i32, offsets);
            if use_reference && needed > shrink {
                self.adjust_ideographs(line, shrink - needed, offsets);
            }
        } else if let Some(next) = next {
            let gap = &self.tokens[line.end..next.start];
            if gap.iter().any(InlineToken::is_mandatory_break) || next.is_empty() {
                return;
            }
            let pull =
                min_kinsoku_pull_width_pt(&self.tokens[next.clone()], &KinsokuSet::default());
            // Word can give up automatic Latin/CJK gaps to pull another glyph.
            let minimum_width = if use_reference {
                word_width(tokens, false) + correction.unwrap_or_default()
            } else {
                width
            };
            // Justified spaces can contract in Word. Keep a small reserve
            // when protecting a measured break from the greedy line breaker.
            let reserve = if use_reference {
                tokens
                    .iter()
                    .filter(|t| t.is_whitespace())
                    .map(|t| t.shrink_pt)
                    .sum::<f64>()
                    + 1.0
            } else {
                0.40
            };
            let expand = (available - minimum_width - word_width(gap, auto_space) - pull + reserve)
                .min(available - width - 0.25);
            if expand > 0.05 {
                let spaces: Vec<_> = line
                    .clone()
                    .filter(|&i| self.tokens[i].is_whitespace() && self.positions[i].adjustable)
                    .map(|i| (self.positions[i].start, self.tokens[i].stretch_pt.max(0.5)))
                    .collect();
                if spaces.is_empty() && use_reference {
                    self.adjust_ideographs(line, expand, offsets);
                } else {
                    let capacity: f64 = spaces.iter().map(|(_, pt)| *pt).sum();
                    let on_spaces = if use_reference {
                        expand.min(capacity * 2.0)
                    } else {
                        expand.min(capacity)
                    };
                    distribute_weighted_dxa(&spaces, (on_spaces * 20.0).ceil() as i32, offsets);
                    if use_reference && expand > on_spaces {
                        self.adjust_ideographs(line, expand - on_spaces, offsets);
                    }
                }
            }
        }
    }

    /// Use at most 1/40 em per ideograph after the punctuation budget is spent.
    /// Never apply this fallback to a guessed break or to an inline object.
    fn adjust_ideographs(&self, line: Range<usize>, delta: f64, offsets: &mut [i32]) {
        let targets: Vec<_> = line
            .filter_map(|i| {
                let token = &self.tokens[i];
                let pos = &self.positions[i];
                (pos.adjustable && token.text.chars().next().is_some_and(is_ideograph))
                    .then_some((pos.start, token.font_size_pt / 40.0))
            })
            .collect();
        let limit: f64 = targets.iter().map(|(_, pt)| *pt).sum();
        let twips = (delta.clamp(-limit, limit) * 20.0).round() as i32;
        distribute_weighted_dxa(&targets, twips, offsets);
    }

    fn shrink_targets(
        &self,
        line: Range<usize>,
        fonts: Option<FontMetricsResolver<'_>>,
        offsets: &[i32],
    ) -> Vec<(usize, f64)> {
        let mut targets = Vec::new();
        for i in line.clone() {
            let t = &self.tokens[i];
            let pos = &self.positions[i];
            if !pos.adjustable || t.text.is_empty() {
                continue;
            }
            let right = (i + 1 < line.end).then(|| &self.tokens[i + 1]);
            let room = if t.is_whitespace() {
                t.shrink_pt
            } else {
                punctuation::capacity(t, right, fonts).unwrap_or(0.0)
            };
            let at = pos.start + t.text.chars().count() - 1;
            let remaining = room + f64::from(offsets[at].min(0)) / 20.0;
            if remaining >= 0.05 {
                targets.push((at, remaining));
            }
        }
        targets
    }
}

pub(super) fn is_ideograph(c: char) -> bool {
    ir::is_cjk_char(c) && c.is_alphabetic()
}

fn word_width(tokens: &[InlineToken], auto_space: bool) -> f64 {
    let mut width = tokens.iter().map(|t| t.width_pt).sum::<f64>();
    for pair in tokens.windows(2) {
        width -= punctuation::native_pair(&pair[0], &pair[1]);
        if auto_space {
            let (left, right) = (&pair[0], &pair[1]);
            if let (Some(a), Some(b)) = (left.text.chars().last(), right.text.chars().next())
                && ((is_ideograph(a) && b.is_ascii_alphanumeric())
                    || (is_ideograph(b) && a.is_ascii_alphanumeric()))
            {
                width += left.font_size_pt.min(right.font_size_pt) / 4.0;
            }
        }
    }
    width
}

fn split_runs<'a>(content: &'a [InlineNode], offsets: &[i32]) -> Vec<ParagraphInlineConstruct<'a>> {
    let mut result = Vec::new();
    let mut cursor = 0;
    for (index, node) in content.iter().enumerate() {
        let InlineNode::Text(run) = node else {
            cursor += usize::from(!matches!(node, InlineNode::Bookmark(_)));
            result.push(ParagraphInlineConstruct::Passthrough(node));
            continue;
        };
        let start = cursor;
        cursor += run.text.chars().count();
        let changes = &offsets[start..cursor];
        let trim = !super::continues_tracking(content.get(index + 1));
        if changes.iter().all(|&v| v == 0) {
            result.push(ParagraphInlineConstruct::Text {
                run: Cow::Borrowed(run),
                char_spacing_dxa: None,
                trim_tracking: trim,
            });
            continue;
        }
        // Clone the formatting without copying the entire paragraph for every
        // piece. Only the last piece ends the original tracking sequence.
        let mut formatting = run.clone();
        formatting.text.clear();
        let mut chars = run.text.chars();
        for slice in changes.chunk_by(|a, b| a == b) {
            let mut piece = formatting.clone();
            piece.text = chars.by_ref().take(slice.len()).collect();
            result.push(ParagraphInlineConstruct::Text {
                run: Cow::Owned(piece),
                char_spacing_dxa: (slice[0] != 0).then_some(slice[0]),
                trim_tracking: trim && chars.as_str().is_empty(),
            });
        }
    }
    debug_assert_eq!(cursor, offsets.len());
    result
}

fn distribute_weighted_dxa(targets: &[(usize, f64)], total_dxa: i32, out_adj: &mut [i32]) {
    let weight_sum: f64 = targets.iter().map(|(_, w)| *w).sum();
    if targets.is_empty() || weight_sum <= 1e-9 || total_dxa == 0 {
        return;
    }
    let mut acc_weight = 0.0_f64;
    let mut prev_assigned = 0_i32;
    for &(char_idx, w) in targets {
        acc_weight += w;
        let target_cum = ((total_dxa as f64) * (acc_weight / weight_sum)).round() as i32;
        let delta = target_cum - prev_assigned;
        prev_assigned = target_cum;
        out_adj[char_idx] += delta;
    }
}

fn min_kinsoku_pull_width_pt(tokens: &[crate::InlineToken], kinsoku: &crate::KinsokuSet) -> f64 {
    let mut w = 0.0_f64;
    for (i, tok) in tokens.iter().enumerate() {
        w += tok.width_pt;
        if tok.is_whitespace() {
            continue;
        }
        let mut next_vis = i + 1;
        while next_vis < tokens.len() && tokens[next_vis].is_whitespace() {
            next_vis += 1;
        }
        let end_ok = !tok.is_kinsoku_line_end_forbidden(kinsoku);
        let start_ok =
            next_vis >= tokens.len() || !tokens[next_vis].is_kinsoku_line_start_forbidden(kinsoku);
        if end_ok && start_ok {
            break;
        }
    }
    w
}

#[cfg(test)]
mod tests;
