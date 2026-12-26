//! Layer 4: Format-specific renderers (SVG, Typst, LLM context Markdown, JSON IR).
//!
//! Strictly consumes `core/` and `ir/` only (zero XML, ZIP, or parser dependencies).

pub mod context;
pub mod svg;
pub mod typst;

use crate::ir::{Block, ExtractedDocument, Inline};

/// Render derived `DrawingScene` SVG assets and `MathNode` Typst strings into the IR document.
pub fn materialize_document(doc: &mut ExtractedDocument) {
    for asset in &mut doc.assets {
        if let Some(scene) = &asset.drawing {
            asset.bytes = svg::render_scene_to_svg(scene).into_bytes();
        }
    }

    materialize_block_math(&mut doc.blocks);

    for sec in &mut doc.sections {
        for hf in &mut sec.headers {
            materialize_block_math(&mut hf.blocks);
            hf.text_summary = summarize_blocks(&hf.blocks);
        }
        for hf in &mut sec.footers {
            materialize_block_math(&mut hf.blocks);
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

fn materialize_block_math(blocks: &mut [Block]) {
    for block in blocks.iter_mut() {
        match block {
            Block::Heading { inlines, .. }
            | Block::Paragraph { inlines, .. }
            | Block::ListItem { inlines, .. } => materialize_inline_math(inlines),
            Block::EquationBlock {
                ast, typst_math, ..
            } => {
                *typst_math = typst::math::render_math(ast);
            }
            Block::Table(tbl) => {
                for row in &mut tbl.rows {
                    for cell in &mut row.cells {
                        materialize_block_math(&mut cell.blocks);
                    }
                }
            }
            _ => {}
        }
    }
}

fn materialize_inline_math(inlines: &mut [Inline]) {
    for inline in inlines.iter_mut() {
        match inline {
            Inline::InlineMath { ast, typst_math } => {
                *typst_math = typst::math::render_math(ast);
            }
            Inline::Link { runs, .. } => materialize_inline_math(runs),
            _ => {}
        }
    }
}
