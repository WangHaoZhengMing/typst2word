//! Project text and indivisible objects into one coordinate system. Only ordinary
//! text can receive a spacing change. Objects stay in the original inline tree.

use ir::{EquationLayoutMetricsIr, InlineNode, ScriptKindIr, TextRunIr};

use super::content_has_cjk_chars;
use crate::text_run::TextRunConstruct;
use crate::{FontMetricsResolver, InlineSpan, InlineToken, WordFontMetricsProvider};

pub fn continues_tracking(next: Option<&InlineNode>) -> bool {
    matches!(next, Some(InlineNode::Text(run))
        if run.tracking_pt.is_some_and(|t| t > 0.05)
            && !run.text.starts_with(char::is_whitespace))
}

/// One entry per token. An object consumes one adjustment slot but contributes
/// no baseline characters, just like the reference-layout baseline collector.
pub(super) struct Position {
    pub start: usize,
    pub baseline_chars: usize,
    pub adjustable: bool,
}

#[derive(Default)]
pub(super) struct MeasuredParagraph {
    pub tokens: Vec<InlineToken>,
    pub positions: Vec<Position>,
    pub chars: usize,
}

impl MeasuredParagraph {
    pub fn measure(content: &[InlineNode], inherited_pt: f64) -> Option<Self> {
        Self::measure_with_fonts(content, inherited_pt, None)
    }

    pub fn measure_with_fonts(
        content: &[InlineNode],
        inherited_pt: f64,
        fonts: Option<FontMetricsResolver<'_>>,
    ) -> Option<Self> {
        let mut result = Self::default();
        let metrics = WordFontMetricsProvider::new();
        let has_cjk = content_has_cjk_chars(content);
        let fallback = if has_cjk {
            "Heiti SC"
        } else {
            "Libertinus Serif"
        };
        for (i, node) in content.iter().enumerate() {
            let mut baseline = false;
            let mut adjustable = false;
            let mut trim_pt = 0.0;
            let span = match node {
                InlineNode::Text(run) => {
                    baseline = true;
                    adjustable = run.script == ScriptKindIr::Normal && !run.smallcaps;
                    let solved = TextRunConstruct::solve(run);
                    let size = solved.glyph_size_pt(run.script, inherited_pt);
                    let family = solved.font_family.unwrap_or(if run.is_code {
                        "Courier New"
                    } else {
                        fallback
                    });
                    if let Some(pt) = run.tracking_pt.filter(|t| *t > 0.05)
                        && !continues_tracking(content.get(i + 1))
                    {
                        trim_pt = (pt * 20.0).round() / 20.0;
                    }
                    InlineSpan::new(&run.text, size)
                        .with_font(family)
                        .with_tracking(solved.char_spacing_dxa.unwrap_or(0) as f64 / 20.0)
                }
                InlineNode::Bookmark(_) => continue,
                InlineNode::LineBreak => InlineSpan::new("\n", inherited_pt),
                InlineNode::Tab | InlineNode::LeaderTab(_) | InlineNode::UnsupportedInline(_) => {
                    // Tab stops depend on the current cursor, not a fixed advance.
                    return None;
                }
                _ => {
                    let width = object_width(node, inherited_pt)?;
                    InlineSpan::new("\u{fffc}", inherited_pt).with_explicit_width(width)
                }
            };
            let tracking = span.tracking_pt;
            let face = fonts.and_then(|f| f.lookup_face(span.font_family.as_deref()?));
            let mut tokens = crate::linebreak::tokenize_word_run(span, &metrics);
            if let Some(face) = face.filter(|f| has_cjk && f.upem > 0 && baseline) {
                for token in &mut tokens {
                    for (ch, advance) in token.text.chars().zip(&mut token.char_widths_pt) {
                        if let Some(glyph) = face.glyphs.get(&ch) {
                            let pt = f64::from(glyph.advance) * token.font_size_pt
                                / f64::from(face.upem);
                            token.width_pt += pt + tracking - *advance;
                            *advance = pt + tracking;
                        }
                    }
                }
            }
            if let InlineNode::Text(run) = node
                && run.bold
                && run
                    .font_family
                    .as_deref()
                    .is_some_and(uses_synthetic_cjk_bold)
            {
                for token in &mut tokens {
                    if token.kind == crate::TokenKind::CjkChar {
                        let delta = token.font_size_pt * (5.0 / 256.0);
                        token.width_pt += delta;
                        token.char_widths_pt[0] += delta;
                    }
                }
            }
            if let Some(last) = tokens.last_mut() {
                last.width_pt -= trim_pt;
                if let Some(advance) = last.char_widths_pt.last_mut() {
                    *advance -= trim_pt;
                }
            }
            for token in tokens {
                let count = token.text.chars().count();
                result.positions.push(Position {
                    start: result.chars,
                    baseline_chars: if baseline
                        && !token.is_whitespace()
                        && !token.is_mandatory_break()
                    {
                        count
                    } else {
                        0
                    },
                    adjustable,
                });
                result.chars += count;
                result.tokens.push(token);
            }
        }
        Some(result)
    }
}

/// Word for Mac synthesizes bold for these regular-only faces. At 10, 12,
/// 14 and 16pt its advance increases by five design units per 256. Families
/// with an actual bold face (e.g. Songti SC) retain the regular CJK advance.
fn uses_synthetic_cjk_bold(family: &str) -> bool {
    matches!(family, "宋体" | "黑体")
        || family.eq_ignore_ascii_case("SimSun")
        || family.eq_ignore_ascii_case("SimHei")
}

fn object_width(node: &InlineNode, inherited_pt: f64) -> Option<f64> {
    match node {
        InlineNode::EquationInline(eq) => Some(match eq.layout_metrics {
            EquationLayoutMetricsIr::Measured { width_pt, .. } => width_pt,
            EquationLayoutMetricsIr::Unmeasured {
                context_font_size_pt,
                ..
            } => context_font_size_pt,
        }),
        InlineNode::ShapeInline(s) => Some(if s.placed_offset_pt.is_some() {
            0.0
        } else {
            s.width_pt
        }),
        InlineNode::CetzInline(c) => Some(c.width_pt),
        InlineNode::ImageInline(img) => Some(if img.placed_offset_pt.is_some() {
            0.0
        } else {
            img.width_pt
        }),
        InlineNode::HorizontalSpace { width_pt, .. } => Some(*width_pt),
        InlineNode::Footnote { number_text, .. } => {
            let marker = InlineNode::Text(TextRunIr {
                text: number_text.clone(),
                font_size_pt: Some(inherited_pt),
                script: ScriptKindIr::Super,
                ..Default::default()
            });
            measured_width(&[marker], inherited_pt)
        }
        InlineNode::Link { content, .. }
        | InlineNode::Field { content, .. }
        | InlineNode::Ref { content, .. }
        | InlineNode::Citation { content, .. } => measured_width(content, inherited_pt),
        _ => None,
    }
}

fn measured_width(content: &[InlineNode], inherited_pt: f64) -> Option<f64> {
    let measured = MeasuredParagraph::measure(content, inherited_pt)?;
    Some(measured.tokens.iter().map(|t| t.width_pt).sum())
}
