//! Map shaped Typst origins to Word character spacing. Each entry targets the
//! end of a token, so Latin words and non-text inlines keep their identities.

use super::measure::MeasuredParagraph;
use super::punctuation;
use crate::FontMetricsResolver;
use std::ops::Range;

/// Indices of visible tokens and their starting positions in points.
pub(super) struct Origins(Vec<(usize, f64)>);

impl MeasuredParagraph {
    pub(super) fn map_origins(
        &self,
        line: Range<usize>,
        source: &ir::LineOriginsIr,
    ) -> Option<Origins> {
        let mut origins = Vec::new();
        let mut chars = source.text.chars();
        let mut at = 0;
        for i in line {
            let token = &self.tokens[i];
            if token.is_whitespace() {
                continue;
            }
            let count = self.positions[i].baseline_chars;
            if count == 0 || !token.text.chars().eq(chars.by_ref().take(count)) {
                return None;
            }
            origins.push((i, f64::from(*source.x_centipt.get(at)?) / 100.0));
            at += count;
        }
        (chars.next().is_none()
            && at == source.x_centipt.len()
            && source.x_centipt.first() == Some(&0)
            && source.x_centipt.windows(2).all(|p| p[1] > p[0]))
        .then_some(Origins(origins))
    }

    /// A short, justified first line can reach Typst's stretch limit before
    /// filling the column. Do not let Word stretch it a second time. Only
    /// narrow the column when the last line fits and the first ends in a
    /// full-width ideograph with a known advance.
    pub(super) fn short_column_inset(&self, rows: &[Origins], first: f64, rest: f64) -> f64 {
        let [head, tail] = rows else { return 0.0 };
        let (Some(&(i, x)), Some(&(j, y))) = (head.0.last(), tail.0.last()) else {
            return 0.0;
        };
        let last = &self.tokens[i];
        if !last.text.starts_with(super::spacing::is_ideograph) {
            return 0.0;
        }
        let inset = first - x - last.width_pt - 0.25;
        if inset > last.font_size_pt && y + self.tokens[j].width_pt + 0.25 < rest - inset {
            inset
        } else {
            0.0
        }
    }

    /// Match the distance between successive token origins. This includes any
    /// real spaces and the script-specific spacing Typst chose on this line.
    /// Carry sub-twip errors forward instead of rounding the same way at every
    /// character. Corrections below 0.1pt can wait to avoid tiny run fragments.
    pub(super) fn align_origins(
        &self,
        origins: &Origins,
        fonts: Option<FontMetricsResolver<'_>>,
        offsets: &mut [i32],
    ) -> f64 {
        let mut correction = 0.0;
        let mut pen = 0.0;
        for pair in origins.0.windows(2) {
            let (i, _) = pair[0];
            let (j, target) = pair[1];
            let left = &self.tokens[i];
            let right = &self.tokens[j];
            let space = i + 1 < j;
            let native = if space {
                0.0
            } else {
                punctuation::native_pair(left, right)
            };
            pen += self.tokens[i..j].iter().map(|t| t.width_pt).sum::<f64>() - native;
            let pos = &self.positions[j - 1];
            if !pos.adjustable || (native > 0.0 && target - pen < 0.25) {
                continue;
            }
            let em = left.font_size_pt.min(right.font_size_pt);
            let room = if space {
                self.tokens[j - 1].width_pt.max(0.0) * 0.75
            } else {
                punctuation::capacity(left, Some(right), fonts).unwrap_or(em / 40.0)
            };
            let wanted = target - pen;
            if wanted.abs() < 0.1 {
                continue;
            }
            let twips = (wanted * 20.0)
                .round()
                .clamp(-(room * 20.0).floor(), (em * 10.0).floor()) as i32;
            offsets[self.positions[j].start - 1] += twips;
            correction += f64::from(twips);
            pen += f64::from(twips) / 20.0;
        }
        correction / 20.0
    }
}
