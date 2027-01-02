//! Word Heading Construct (`Title` and `Heading1`..`Heading6`).
//!
//! Solves heading style ID, `w:before`, `w:after`, `w:line`, alignment, and optional
//! numbering prefix runs.

use std::collections::BTreeMap;

use crate::font_metrics::estimate_text_advance_pt;
use crate::objects::paragraph::compute_line_spacing_dxa_with_metrics;
use crate::units::pt_to_dxa;
use ir::{FontFaceMetricsIr, HAlignIr, InlineNode, TextRunIr};

/// Solved Word construct for a `Heading` (`Heading1`..`Heading6`) paragraph.
#[derive(Debug, Clone)]
pub struct HeadingConstruct {
    pub style_id: String,
    pub before_dxa: i64,
    pub after_dxa: i64,
    pub line_dxa: i64,
    pub align: HAlignIr,
    /// Hanging indent (`dxa`) for left-aligned numbered headings so wrapped lines align under
    /// the heading title rather than under the numbering prefix (`left - hanging == 0` on line 1).
    pub hanging_dxa: i64,
    pub prefix_runs: Vec<TextRunIr>,
}

impl HeadingConstruct {
    pub fn solve(
        level: usize,
        numbering: Option<&str>,
        content: &[InlineNode],
        align: HAlignIr,
        collapse_before: bool,
        compact_after: bool,
    ) -> Self {
        Self::solve_with_metrics(
            level,
            numbering,
            content,
            align,
            0.0,
            collapse_before,
            compact_after,
            &BTreeMap::new(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn solve_with_metrics(
        level: usize,
        numbering: Option<&str>,
        content: &[InlineNode],
        align: HAlignIr,
        explicit_hanging_indent_pt: f64,
        collapse_before: bool,
        compact_after: bool,
        font_metrics: &BTreeMap<String, FontFaceMetricsIr>,
    ) -> Self {
        Self::solve_with_numbering(
            level,
            numbering,
            &[],
            content,
            align,
            explicit_hanging_indent_pt,
            collapse_before,
            compact_after,
            font_metrics,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn solve_with_numbering(
        level: usize,
        numbering: Option<&str>,
        numbering_runs: &[TextRunIr],
        content: &[InlineNode],
        align: HAlignIr,
        explicit_hanging_indent_pt: f64,
        collapse_before: bool,
        compact_after: bool,
        font_metrics: &BTreeMap<String, FontFaceMetricsIr>,
    ) -> Self {
        let style_id = format!("Heading{}", level.clamp(1, 6));
        let default_sz = match level {
            1 => 15.4,
            2 => 13.2,
            _ => 11.0,
        };
        let sz_pt = content
            .iter()
            .find_map(|inl| {
                if let InlineNode::Text(r) = inl {
                    r.font_size_pt
                } else {
                    None
                }
            })
            .unwrap_or(default_sz);

        let (before_dxa, after_dxa, line_dxa) = if level >= 2 && sz_pt <= 13.0 {
            let line_dxa = compute_line_spacing_dxa_with_metrics(
                content,
                Some(0.65 * sz_pt),
                font_metrics,
                None,
            );
            let before_dxa = if collapse_before {
                0
            } else {
                pt_to_dxa(sz_pt * 0.567)
            };
            let after_dxa = if compact_after {
                20
            } else {
                // Solid blocks (`Table`, `ShapeBlock`, `Figure`, `List`) have zero internal top
                // leading, so `0.55em` Typst gap minus `~0.23em` heading descent leaves `0.32em`
                // (while `Heading -> Heading` still collapses to the next heading's `0.567em` `w:before`).
                pt_to_dxa(sz_pt * 0.32)
            };
            (before_dxa, after_dxa, line_dxa)
        } else {
            let line_dxa = compute_line_spacing_dxa_with_metrics(content, None, font_metrics, None);
            let before_dxa = if collapse_before {
                0
            } else if level == 1 {
                if line_dxa < 200 { 224 } else { 240 }
            } else {
                160
            };
            let after_dxa = if compact_after {
                if line_dxa < 200 { 0 } else { 16 }
            } else {
                80
            };
            (before_dxa, after_dxa, line_dxa)
        };

        let mut prefix_runs = Vec::new();
        if let Some(number) = numbering {
            if numbering_runs.is_empty() {
                // Older IR only records a string. Keep the body style as its fallback.
                let body = content.iter().find_map(|inline| match inline {
                    InlineNode::Text(run) => Some(run),
                    _ => None,
                });
                prefix_runs.push(TextRunIr {
                    text: number.to_owned(),
                    font_family: body.and_then(|run| run.font_family.clone()),
                    font_size_pt: Some(sz_pt),
                    bold: body.is_none_or(|run| run.bold),
                    color: body.and_then(|run| run.color.clone()),
                    tracking_pt: body.and_then(|run| run.tracking_pt),
                    ..Default::default()
                });
            } else {
                prefix_runs.extend_from_slice(numbering_runs);
            }
            if !number.ends_with(['、', '．', '）'])
                && let Some(last) = prefix_runs.last_mut()
                && !last.text.ends_with(char::is_whitespace)
            {
                last.text.push(' ');
            }
        }

        let hanging_dxa = if !matches!(align, HAlignIr::Left | HAlignIr::Justify) {
            0
        } else if explicit_hanging_indent_pt > 0.5 {
            pt_to_dxa(explicit_hanging_indent_pt)
        } else {
            let width_pt = prefix_runs
                .iter()
                .map(|run| {
                    let family = run.font_family.as_deref();
                    let face = family.and_then(|fam| font_metrics.get(fam));
                    estimate_text_advance_pt(
                        &run.text,
                        family,
                        face,
                        run.font_size_pt.unwrap_or(sz_pt),
                        run.bold,
                    ) + run.tracking_pt.unwrap_or_default() * run.text.chars().count() as f64
                })
                .sum::<f64>();
            pt_to_dxa(width_pt).max(0)
        };

        Self {
            style_id,
            before_dxa,
            after_dxa,
            line_dxa,
            align,
            hanging_dxa,
            prefix_runs,
        }
    }
}
