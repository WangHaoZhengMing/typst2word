//! Dominant body typography discovery, color palette collection, and document stats.
//!
//! Uses `BTreeMap` accumulators throughout so tie-breaking is 100% deterministic.

use std::collections::BTreeMap;

use crate::core::typography::font_substitution_hint;
use crate::core::units::round2;
use crate::ir::{
    Block, ColorUsage, DesignSystem, DocumentStats, ExtractedDocument, FontUsage, HAlign,
    HeadingStyleSummary, Inline, ParaStyle, RunStyle, StyleCatalog, StyleUsageEntry,
    inlines_plain_text,
};

#[derive(Default)]
struct MetricsCollector {
    stats: DocumentStats,
    heading_styles: BTreeMap<u8, HeadingStyleSummary>,
    ascii_font_weights: BTreeMap<String, usize>,
    ea_font_weights: BTreeMap<String, usize>,
    all_font_weights: BTreeMap<String, usize>,
    size_weights: BTreeMap<i32, usize>,
    color_counts: BTreeMap<String, usize>,
    align_weights: BTreeMap<HAlign, usize>,
    line_mult_weights: BTreeMap<i32, usize>,
    indent_chars_weights: BTreeMap<i32, usize>,
    indent_pt_weights: BTreeMap<i32, usize>,
    space_after_weights: BTreeMap<i32, usize>,
    named_style_counts: BTreeMap<String, usize>,
}

pub fn build_design_system(doc: &ExtractedDocument, catalog: &StyleCatalog) -> DesignSystem {
    let mut collector = MetricsCollector {
        stats: doc.design_system.stats.clone(),
        ..MetricsCollector::default()
    };

    for block in &doc.blocks {
        collector.visit_block(block, false);
    }

    let body_run = RunStyle {
        font_ascii: top_key(&collector.ascii_font_weights)
            .or_else(|| catalog.doc_default_run.font_ascii.clone()),
        font_east_asia: top_key(&collector.ea_font_weights)
            .or_else(|| catalog.doc_default_run.font_east_asia.clone()),
        size_pt: top_key(&collector.size_weights)
            .map(|k| round2(k as f32 / 10.0))
            .or(catalog.doc_default_run.size_pt)
            .or(Some(10.5)),
        bold: Some(false),
        italic: Some(false),
        ..RunStyle::default()
    };

    let body_para = ParaStyle {
        align: top_key(&collector.align_weights),
        line_spacing_mult: top_key(&collector.line_mult_weights)
            .map(|k| round2(k as f32 / 100.0)),
        first_line_chars: top_key(&collector.indent_chars_weights)
            .filter(|&k| k > 0)
            .map(|k| round2(k as f32 / 100.0)),
        first_line_indent_pt: top_key(&collector.indent_pt_weights)
            .filter(|&k| k > 0)
            .map(|k| round2(k as f32 / 10.0)),
        space_after_pt: top_key(&collector.space_after_weights)
            .map(|k| round2(k as f32 / 10.0)),
        ..ParaStyle::default()
    };

    let mut fonts_used: Vec<FontUsage> = collector
        .all_font_weights
        .into_iter()
        .map(|(family, char_count)| {
            let substitution_hint = font_substitution_hint(&family).map(str::to_string);
            FontUsage {
                family,
                char_count,
                substitution_hint,
            }
        })
        .collect();
    fonts_used.sort_by(|a, b| b.char_count.cmp(&a.char_count).then(a.family.cmp(&b.family)));

    let mut color_palette: Vec<ColorUsage> = collector
        .color_counts
        .into_iter()
        .filter(|(hex, _)| hex != "#000000" && hex != "#FFFFFF")
        .map(|(hex, usage_count)| ColorUsage { hex, usage_count })
        .collect();
    color_palette.sort_by(|a, b| b.usage_count.cmp(&a.usage_count).then(a.hex.cmp(&b.hex)));

    let mut named_styles_used: Vec<StyleUsageEntry> = collector
        .named_style_counts
        .into_iter()
        .map(|(style_id, count)| {
            if let Some(def) = catalog.named_styles.get(&style_id) {
                StyleUsageEntry {
                    style_id,
                    name: def.name.clone(),
                    count,
                    effective_run: def.effective_run.clone(),
                    effective_para: def.effective_para.clone(),
                }
            } else {
                StyleUsageEntry {
                    style_id: style_id.clone(),
                    name: style_id,
                    count,
                    effective_run: catalog.doc_default_run.clone(),
                    effective_para: ParaStyle::default(),
                }
            }
        })
        .collect();
    named_styles_used.sort_by(|a, b| b.count.cmp(&a.count).then(a.style_id.cmp(&b.style_id)));

    let mut stats = collector.stats;
    stats.total_blocks = doc.blocks.len();
    stats.footnotes = doc.footnotes.len();
    stats.comments = doc.comments.len();
    stats.fallbacks = doc.fallbacks.len();

    DesignSystem {
        body_run,
        body_para,
        heading_styles: collector.heading_styles,
        fonts_used,
        color_palette,
        theme_colors: catalog.theme_colors.clone(),
        named_styles_used,
        pseudo_headings: Vec::new(),
        stats,
    }
}

impl MetricsCollector {
    fn visit_block(&mut self, block: &Block, in_table: bool) {
        match block {
            Block::Heading {
                level,
                style_id,
                style_name,
                numbering_hint,
                p_style,
                inlines,
                ..
            } => {
                self.stats.headings += 1;
                if let Some(sid) = style_id {
                    *self.named_style_counts.entry(sid.clone()).or_insert(0) += 1;
                }
                let first_run_style = first_text_run_style(inlines);
                self.heading_styles
                    .entry(*level)
                    .and_modify(|h| h.count += 1)
                    .or_insert_with(|| HeadingStyleSummary {
                        level: *level,
                        count: 1,
                        sample_style_name: style_name.clone().or_else(|| style_id.clone()),
                        run_style: first_run_style.unwrap_or_default(),
                        para_style: p_style.clone(),
                        numbering_pattern: numbering_hint.clone(),
                    });
                self.visit_inlines(inlines, false);
            }
            Block::Paragraph {
                style_id,
                p_style,
                inlines,
                ..
            } => {
                self.stats.paragraphs += 1;
                if let Some(sid) = style_id {
                    *self.named_style_counts.entry(sid.clone()).or_insert(0) += 1;
                }
                let char_len = inlines_plain_text(inlines).chars().count().max(1);
                if !in_table {
                    if let Some(a) = p_style.align {
                        *self.align_weights.entry(a).or_insert(0) += char_len;
                    }
                    if let Some(lm) = p_style.line_spacing_mult {
                        *self
                            .line_mult_weights
                            .entry((lm * 100.0).round() as i32)
                            .or_insert(0) += char_len;
                    }
                    if let Some(fc) = p_style.first_line_chars {
                        *self
                            .indent_chars_weights
                            .entry((fc * 100.0).round() as i32)
                            .or_insert(0) += char_len;
                    }
                    if let Some(fp) = p_style.first_line_indent_pt {
                        *self
                            .indent_pt_weights
                            .entry((fp * 10.0).round() as i32)
                            .or_insert(0) += char_len;
                    }
                    let sa = p_style.space_after_pt.unwrap_or(0.0);
                    *self
                        .space_after_weights
                        .entry((sa * 10.0).round() as i32)
                        .or_insert(0) += char_len;
                }
                if let Some(shd) = &p_style.shading_hex {
                    *self.color_counts.entry(shd.clone()).or_insert(0) += 1;
                }
                self.visit_inlines(inlines, !in_table);
            }
            Block::ListItem { inlines, .. } => {
                self.stats.list_items += 1;
                self.visit_inlines(inlines, !in_table);
            }
            Block::Table(tbl) => {
                self.stats.tables += 1;
                for row in &tbl.rows {
                    for cell in &row.cells {
                        if let Some(fill) = &cell.fill_hex {
                            *self.color_counts.entry(fill.clone()).or_insert(0) += 1;
                        }
                        for b in &cell.blocks {
                            self.visit_block(b, true);
                        }
                    }
                }
            }
            Block::EquationBlock { .. } => {
                self.stats.equations += 1;
            }
            Block::ImageBlock { .. } => {
                self.stats.images += 1;
            }
            Block::Fallback(_)
            | Block::HorizontalRule
            | Block::VerticalSpace { .. }
            | Block::PageBreak
            | Block::SectionBreak { .. } => {}
        }
    }

    fn visit_inlines(&mut self, inlines: &[Inline], count_for_body: bool) {
        for inline in inlines {
            match inline {
                Inline::Text { text, style } => {
                    let n = text.chars().filter(|c| !c.is_whitespace()).count();
                    if n == 0 {
                        continue;
                    }
                    if let Some(f) = &style.font_ascii {
                        *self.all_font_weights.entry(f.clone()).or_insert(0) += n;
                        if count_for_body {
                            *self.ascii_font_weights.entry(f.clone()).or_insert(0) += n;
                        }
                    }
                    if let Some(f) = &style.font_east_asia {
                        *self.all_font_weights.entry(f.clone()).or_insert(0) += n;
                        if count_for_body {
                            *self.ea_font_weights.entry(f.clone()).or_insert(0) += n;
                        }
                    }
                    if count_for_body && let Some(sz) = style.size_pt {
                        *self
                            .size_weights
                            .entry((sz * 10.0).round() as i32)
                            .or_insert(0) += n;
                    }
                    if let Some(c) = &style.color_hex {
                        *self.color_counts.entry(c.clone()).or_insert(0) += 1;
                    }
                }
                Inline::Link { runs, .. } => self.visit_inlines(runs, count_for_body),
                Inline::InlineMath { .. } => self.stats.equations += 1,
                Inline::Image { .. } => self.stats.images += 1,
                _ => {}
            }
        }
    }
}

fn first_text_run_style(inlines: &[Inline]) -> Option<RunStyle> {
    for i in inlines {
        match i {
            Inline::Text { text, style } if !text.trim().is_empty() => return Some(style.clone()),
            Inline::Link { runs, .. } => {
                if let Some(s) = first_text_run_style(runs) {
                    return Some(s);
                }
            }
            _ => {}
        }
    }
    None
}

fn top_key<K: Clone + Ord>(map: &BTreeMap<K, usize>) -> Option<K> {
    map.iter()
        .max_by(|(k1, c1), (k2, c2)| c1.cmp(c2).then_with(|| k2.cmp(k1)))
        .map(|(k, _)| k.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_key_breaks_ties_deterministically() {
        let mut counts = BTreeMap::new();
        counts.insert("Times New Roman".to_string(), 10);
        counts.insert("Arial".to_string(), 10);
        assert_eq!(top_key(&counts).as_deref(), Some("Arial"));
    }
}
