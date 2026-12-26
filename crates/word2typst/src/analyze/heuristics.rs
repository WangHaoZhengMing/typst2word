//! Pseudo-heading detection heuristics for paragraphs lacking explicit Word Heading styles.

use std::collections::BTreeMap;

use crate::core::units::round2;
use crate::ir::{
    Block, HAlign, Inline, PseudoHeadingCandidate, RunStyle, inlines_plain_text,
};

pub fn detect_pseudo_headings(
    blocks: &[Block],
    body_size_pt: f32,
) -> Vec<PseudoHeadingCandidate> {
    let mut groups: BTreeMap<(String, i32, bool), Vec<String>> = BTreeMap::new();

    for block in blocks {
        let Block::Paragraph {
            p_style, inlines, ..
        } = block
        else {
            continue;
        };

        let text = inlines_plain_text(inlines).trim().to_string();
        let char_count = text.chars().count();
        if char_count == 0 || char_count > 60 {
            continue;
        }
        if text.ends_with('。') || text.ends_with('.') || text.ends_with('；') {
            continue;
        }

        let text_runs: Vec<&RunStyle> = inlines
            .iter()
            .filter_map(|i| match i {
                Inline::Text { text, style } if !text.trim().is_empty() => Some(style),
                _ => None,
            })
            .collect();
        if text_runs.is_empty() {
            continue;
        }

        let first = text_runs[0];
        let size = first.size_pt.unwrap_or(body_size_pt);
        let all_bold = text_runs.iter().all(|r| r.bold == Some(true));
        let all_same_size = text_runs
            .iter()
            .all(|r| (r.size_pt.unwrap_or(body_size_pt) - size).abs() < 0.2);

        if !all_same_size {
            continue;
        }

        let clearly_larger = size >= body_size_pt + 1.0;
        let prominent_bold = all_bold
            && (p_style.keep_next == Some(true)
                || p_style.space_before_pt.unwrap_or(0.0) >= 4.0
                || p_style.align == Some(HAlign::Center)
                || char_count <= 28);

        if clearly_larger || prominent_bold {
            let font_sig = first
                .font_east_asia
                .clone()
                .or_else(|| first.font_ascii.clone())
                .unwrap_or_else(|| "default".to_string());
            let key = (font_sig, (size * 10.0).round() as i32, all_bold);
            groups.entry(key).or_default().push(text);
        }
    }

    let mut candidates: Vec<PseudoHeadingCandidate> = groups
        .into_iter()
        .filter(|(_, samples)| {
            samples.len() >= 2
                || samples
                    .first()
                    .map(|s| s.chars().count() <= 30)
                    .unwrap_or(false)
        })
        .map(|((font_signature, size_tenths, bold), samples)| {
            let count = samples.len();
            let preview: Vec<String> = samples.into_iter().take(4).collect();
            PseudoHeadingCandidate {
                font_signature,
                size_pt: round2(size_tenths as f32 / 10.0),
                bold,
                count,
                samples: preview,
                suggested_level: 1,
            }
        })
        .collect();

    candidates.sort_by(|a, b| {
        b.size_pt
            .partial_cmp(&a.size_pt)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.bold.cmp(&a.bold))
            .then(b.count.cmp(&a.count))
    });

    for (idx, c) in candidates.iter_mut().enumerate() {
        c.suggested_level = ((idx + 1) as u8).min(4);
    }

    candidates
}
