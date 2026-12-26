//! IR normalization pass: inline coalescing, single-image paragraph promotion,
//! and vertical space coalescing/pruning.

use std::collections::HashMap;

use crate::core::units::round2;
use crate::ir::{Block, ExtractedDocument, Inline};

pub fn normalize_document(doc: &mut ExtractedDocument) {
    let labels_by_path: HashMap<String, Vec<String>> = doc
        .assets
        .iter()
        .filter(|a| !a.extracted_labels.is_empty())
        .map(|a| (a.rel_path.clone(), a.extracted_labels.clone()))
        .collect();

    normalize_block_list(&mut doc.blocks, false, &labels_by_path);

    for sec in &mut doc.sections {
        for hf in &mut sec.headers {
            normalize_block_list(&mut hf.blocks, false, &labels_by_path);
            hf.text_summary = summarize_blocks(&hf.blocks);
        }
        for hf in &mut sec.footers {
            normalize_block_list(&mut hf.blocks, false, &labels_by_path);
            hf.text_summary = summarize_blocks(&hf.blocks);
        }
    }
}

fn summarize_blocks(blocks: &[Block]) -> String {
    blocks
        .iter()
        .map(Block::plain_text)
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>()
        .join(" | ")
}

fn normalize_block_list(
    blocks: &mut Vec<Block>,
    is_cell: bool,
    labels_by_path: &HashMap<String, Vec<String>>,
) {
    for block in blocks.iter_mut() {
        match block {
            Block::Heading { inlines, .. } | Block::ListItem { inlines, .. } => {
                let old = std::mem::take(inlines);
                *inlines = coalesce_inlines(old);
            }
            Block::Paragraph { p_style, inlines, .. } => {
                let old = std::mem::take(inlines);
                let coalesced = coalesce_inlines(old);
                if let Some(promoted) =
                    try_promote_single_image(&coalesced, p_style.align, labels_by_path)
                {
                    *block = promoted;
                } else {
                    *inlines = coalesced;
                }
            }
            Block::Table(tbl) => {
                for row in &mut tbl.rows {
                    for cell in &mut row.cells {
                        if !cell.covered {
                            normalize_block_list(&mut cell.blocks, true, labels_by_path);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    normalize_vertical_spaces(blocks, is_cell);
}

pub fn coalesce_inlines(inlines: Vec<Inline>) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::with_capacity(inlines.len());
    for item in inlines {
        match item {
            Inline::Text { text, style } => {
                if text.is_empty() {
                    continue;
                }
                if let Some(Inline::Text {
                    text: prev_text,
                    style: prev_style,
                }) = out.last_mut()
                    && *prev_style == style
                {
                    prev_text.push_str(&text);
                    continue;
                }
                out.push(Inline::Text { text, style });
            }
            Inline::Link {
                target,
                internal,
                runs,
            } => {
                let coalesced_runs = coalesce_inlines(runs);
                if !coalesced_runs.is_empty() {
                    out.push(Inline::Link {
                        target,
                        internal,
                        runs: coalesced_runs,
                    });
                }
            }
            other => out.push(other),
        }
    }
    out
}

fn try_promote_single_image(
    inlines: &[Inline],
    para_align: Option<crate::ir::HAlign>,
    labels_by_path: &HashMap<String, Vec<String>>,
) -> Option<Block> {
    let non_ws: Vec<&Inline> = inlines
        .iter()
        .filter(|i| !matches!(i, Inline::Text { text, .. } if text.trim().is_empty()))
        .collect();
    if non_ws.len() == 1
        && let Inline::Image {
            asset_path,
            typst_supported,
            width_pt,
            height_pt,
            alt,
        } = non_ws[0]
    {
        let extracted_labels = labels_by_path
            .get(asset_path)
            .cloned()
            .unwrap_or_default();
        return Some(Block::ImageBlock {
            asset_path: asset_path.clone(),
            typst_supported: *typst_supported,
            width_pt: *width_pt,
            height_pt: *height_pt,
            alt: alt.clone(),
            align: para_align,
            extracted_labels,
        });
    }
    None
}

/// Coalesce consecutive empty paragraphs into a single `Block::VerticalSpace`,
/// and prune meaningless trailing or pre-pagebreak vertical spaces.
pub fn normalize_vertical_spaces(blocks: &mut Vec<Block>, is_cell: bool) {
    let mut coalesced: Vec<Block> = Vec::with_capacity(blocks.len());
    for block in blocks.drain(..) {
        match block {
            Block::VerticalSpace {
                height_pt,
                blank_lines,
            } => {
                if let Some(Block::VerticalSpace {
                    height_pt: prev_h,
                    blank_lines: prev_l,
                }) = coalesced.last_mut()
                {
                    *prev_h = round2(*prev_h + height_pt);
                    *prev_l += blank_lines;
                } else {
                    coalesced.push(Block::VerticalSpace {
                        height_pt,
                        blank_lines,
                    });
                }
            }
            Block::PageBreak | Block::SectionBreak { .. } => {
                if matches!(coalesced.last(), Some(Block::VerticalSpace { .. })) {
                    coalesced.pop();
                }
                coalesced.push(block);
            }
            other => coalesced.push(other),
        }
    }

    while matches!(coalesced.last(), Some(Block::VerticalSpace { .. })) {
        coalesced.pop();
    }
    if is_cell {
        while matches!(coalesced.first(), Some(Block::VerticalSpace { .. })) {
            coalesced.remove(0);
        }
    }

    *blocks = coalesced;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{ParaStyle, RunStyle};

    #[test]
    fn coalesces_matching_runs_and_promotes_single_image() {
        let mut labels = HashMap::new();
        labels.insert("assets/fig-01.png".to_string(), vec!["Diagram".to_string()]);
        let style = RunStyle {
            bold: Some(true),
            ..RunStyle::default()
        };
        let mut blocks = vec![
            Block::Paragraph {
                style_id: None,
                style_name: None,
                p_style: ParaStyle::default(),
                inlines: vec![
                    Inline::Text {
                        text: "Hello ".to_string(),
                        style: style.clone(),
                    },
                    Inline::Text {
                        text: "world".to_string(),
                        style,
                    },
                ],
                bookmarks: Vec::new(),
            },
            Block::Paragraph {
                style_id: None,
                style_name: None,
                p_style: ParaStyle {
                    align: Some(crate::ir::HAlign::Center),
                    ..ParaStyle::default()
                },
                inlines: vec![Inline::Image {
                    asset_path: "assets/fig-01.png".to_string(),
                    typst_supported: true,
                    width_pt: Some(100.0),
                    height_pt: Some(50.0),
                    alt: None,
                }],
                bookmarks: Vec::new(),
            },
            Block::VerticalSpace {
                height_pt: 12.0,
                blank_lines: 1,
            },
        ];

        normalize_block_list(&mut blocks, false, &labels);
        assert_eq!(blocks.len(), 2);
        assert!(matches!(
            &blocks[0],
            Block::Paragraph { inlines, .. }
            if matches!(inlines.as_slice(), [Inline::Text { text, .. }] if text == "Hello world")
        ));
        assert!(matches!(
            &blocks[1],
            Block::ImageBlock { align: Some(crate::ir::HAlign::Center), extracted_labels, .. }
            if extracted_labels == &vec!["Diagram".to_string()]
        ));
    }
}
