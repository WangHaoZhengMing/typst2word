//! Punctuation spacing belongs to the boundary between two tokens. Word
//! already tightens certain pairs even with characterSpacingControl=doNotCompress.

use crate::linebreak::{
    is_cjk_left_half_space_punct as opening, is_cjk_right_half_space_punct as closing,
};
use crate::{FontMetricsResolver, InlineToken};

fn single(token: &InlineToken) -> Option<char> {
    let mut chars = token.text.chars();
    let ch = chars.next()?;
    chars.next().is_none().then_some(ch)
}

/// In Word, a closing pair tightens on the right of the first glyph and an
/// opening pair on the left of the second. A closing/opening pair shares one gap.
pub(super) fn native_pair(left: &InlineToken, right: &InlineToken) -> f64 {
    let (Some(a), Some(b)) = (single(left), single(right)) else {
        return 0.0;
    };
    if left.font_family != right.font_family || left.font_size_pt != right.font_size_pt {
        return 0.0;
    }
    if closing(a) && (closing(b) || opening(b)) {
        left.width_pt / 2.0
    } else if opening(a) && opening(b) {
        right.width_pt / 2.0
    } else {
        0.0
    }
}

fn bearing(token: &InlineToken, ch: char, fonts: Option<FontMetricsResolver<'_>>) -> f64 {
    let half = token.font_size_pt * 0.5;
    let Some(face) = fonts.and_then(|f| f.lookup_face(token.font_family.as_deref()?)) else {
        return half;
    };
    let Some(glyph) = face.glyphs.get(&ch).filter(|_| face.upem != 0) else {
        return half;
    };
    ink_clearance(*glyph, face.upem, token.font_size_pt, opening(ch))
}

fn ink_clearance(glyph: ir::GlyphMetricsIr, upem: u16, em: f64, before: bool) -> f64 {
    let blank = if before {
        f64::from(glyph.x_min)
    } else {
        f64::from(glyph.advance) - f64::from(glyph.x_max)
    };
    (blank * em / f64::from(upem)).clamp(0.0, em / 2.0)
}

/// Remaining space that can be removed without consuming the ink. Even at a
/// font change, two facing bearings are alternatives for one spacing property.
pub(super) fn capacity(
    left: &InlineToken,
    right: Option<&InlineToken>,
    fonts: Option<FontMetricsResolver<'_>>,
) -> Option<f64> {
    let after = single(left)
        .filter(|&ch| closing(ch))
        .map(|ch| bearing(left, ch, fonts));
    let Some(right) = right else { return after };
    if native_pair(left, right) > 0.0 {
        return Some(0.0);
    }
    let before = single(right)
        .filter(|&ch| opening(ch))
        .map(|ch| bearing(right, ch, fonts));
    after.into_iter().chain(before).reduce(f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ir::GlyphMetricsIr;

    #[test]
    fn ink_limits_each_side_independently_in_font_units() {
        let glyph = GlyphMetricsIr {
            advance: 1000,
            x_min: 125,
            x_max: 750,
        };
        assert_eq!(ink_clearance(glyph, 1000, 12.0, true), 1.5);
        assert_eq!(ink_clearance(glyph, 1000, 12.0, false), 3.0);
        let overhang = GlyphMetricsIr {
            x_min: -25,
            x_max: 300,
            ..glyph
        };
        assert_eq!(ink_clearance(overhang, 1000, 12.0, true), 0.0);
        assert_eq!(ink_clearance(overhang, 1000, 12.0, false), 6.0);
    }
}
