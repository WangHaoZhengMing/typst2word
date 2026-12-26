//! Layer 2: OOXML XML -> Raw IR parsers.
//!
//! Zero Typst or SVG string formatting happens here.

pub mod context;
pub mod drawing;
pub mod embedded;
pub mod omml;
pub mod paragraph;
pub mod parts;
pub mod section;
pub mod table;

use std::collections::HashMap;

use roxmltree::Node;

use crate::core::{W2tError, W2tResult};
use crate::ir::{Block, ExtractedDocument, SectionSetup};
use crate::ooxml::xml::child;
use crate::ooxml::{DocxPackage, Relationship, StyleResolver};

use self::context::ParseContext;
use self::paragraph::parse_paragraph;
use self::parts::{parse_comments, parse_footnotes, parse_metadata};
use self::section::parse_sect_pr;
use self::table::parse_table;

pub fn parse_document(
    source_name: String,
    pkg: &DocxPackage,
    resolver: &StyleResolver,
) -> W2tResult<ExtractedDocument> {
    let mut ctx = ParseContext::new(pkg, resolver);
    let metadata = parse_metadata(pkg);
    parse_footnotes(pkg, &mut ctx, "word/footnotes.xml", false);
    parse_footnotes(pkg, &mut ctx, "word/endnotes.xml", true);
    parse_comments(pkg, &mut ctx);

    let doc_xml = pkg
        .read_text("word/document.xml")
        .ok_or_else(|| W2tError::MissingPart("word/document.xml (non-UTF8 or absent)".into()))?;
    let doc = roxmltree::Document::parse(doc_xml).map_err(|e| W2tError::XmlParse {
        part: "word/document.xml".to_string(),
        message: e.to_string(),
    })?;
    let doc_rels = pkg.read_rels_for_part("word/document.xml");

    let body = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "body")
        .ok_or_else(|| W2tError::InvalidDocument("word/document.xml has no <w:body>".into()))?;

    let mut blocks = Vec::new();
    let mut sections = Vec::new();

    parse_block_container(body, &doc_rels, &mut ctx, &mut blocks, &mut sections);

    if let Some(sect_pr) = child(body, "sectPr") {
        let idx = sections.len() + 1;
        sections.push(parse_sect_pr(sect_pr, idx, &doc_rels, &mut ctx));
    }
    if sections.is_empty() {
        sections.push(SectionSetup::default());
    }

    let mut all_footnotes: Vec<_> = ctx
        .footnotes
        .into_values()
        .chain(ctx.endnotes.into_values())
        .collect();
    all_footnotes.sort_by(|a, b| a.is_endnote.cmp(&b.is_endnote).then(a.id.cmp(&b.id)));

    let mut extracted = ExtractedDocument {
        source_name,
        metadata,
        sections,
        design_system: Default::default(),
        blocks,
        footnotes: all_footnotes,
        comments: ctx.comments,
        fallbacks: ctx.fallbacks,
        hints: Vec::new(),
        assets: ctx.assets,
    };
    extracted.design_system.stats.tracked_insertions = ctx.tracked_insertions;
    extracted.design_system.stats.tracked_deletions = ctx.tracked_deletions;

    Ok(extracted)
}

pub(crate) fn parse_block_container(
    container: Node<'_, '_>,
    rels: &HashMap<String, Relationship>,
    ctx: &mut ParseContext<'_>,
    out_blocks: &mut Vec<Block>,
    out_sections: &mut Vec<SectionSetup>,
) {
    for node in container.children().filter(|n| n.is_element()) {
        match node.tag_name().name() {
            "p" => parse_paragraph(node, rels, ctx, out_blocks, out_sections),
            "tbl" => {
                if let Some(tbl) = parse_table(node, rels, ctx) {
                    out_blocks.push(Block::Table(Box::new(tbl)));
                }
            }
            "sdt" => {
                if let Some(content) = child(node, "sdtContent") {
                    parse_block_container(content, rels, ctx, out_blocks, out_sections);
                }
            }
            "oMathPara" => {
                let ast = omml::parse_omml(node);
                if !ast.is_empty() {
                    out_blocks.push(Block::EquationBlock {
                        ast,
                        typst_math: String::new(),
                        bookmarks: Vec::new(),
                    });
                }
            }
            _ => {}
        }
    }
}
