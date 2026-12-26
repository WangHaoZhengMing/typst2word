//! Section setup (`<w:sectPr>`) and header/footer part parsers.

use std::collections::HashMap;

use roxmltree::Node;

use crate::core::units::{round2, twips_to_pt};
use crate::ir::{
    Block, FieldKind, HeaderFooter, HeaderFooterVariant, Inline, Orientation, SectionSetup,
};
use crate::ooxml::Relationship;
use crate::ooxml::xml::{attr, child, parse_ooxml_bool};

use super::context::ParseContext;
use super::parse_block_container;

pub fn parse_sect_pr(
    sect_pr: Node<'_, '_>,
    index: usize,
    doc_rels: &HashMap<String, Relationship>,
    ctx: &mut ParseContext<'_>,
) -> SectionSetup {
    let mut setup = SectionSetup {
        index,
        ..SectionSetup::default()
    };

    if let Some(pg_sz) = child(sect_pr, "pgSz") {
        if let Some(w) = attr(pg_sz, "w").and_then(twips_to_pt) {
            setup.width_pt = round2(w);
        }
        if let Some(h) = attr(pg_sz, "h").and_then(twips_to_pt) {
            setup.height_pt = round2(h);
        }
        if let Some(orient) = attr(pg_sz, "orient").and_then(Orientation::from_raw) {
            setup.orientation = orient;
        } else if setup.width_pt > setup.height_pt {
            setup.orientation = Orientation::Landscape;
        }
    }

    if let Some(pg_mar) = child(sect_pr, "pgMar") {
        if let Some(v) = attr(pg_mar, "top").and_then(twips_to_pt) {
            setup.margin_top_pt = round2(v);
        }
        if let Some(v) = attr(pg_mar, "bottom").and_then(twips_to_pt) {
            setup.margin_bottom_pt = round2(v);
        }
        if let Some(v) = attr(pg_mar, "left").and_then(twips_to_pt) {
            setup.margin_left_pt = round2(v);
        }
        if let Some(v) = attr(pg_mar, "right").and_then(twips_to_pt) {
            setup.margin_right_pt = round2(v);
        }
        if let Some(v) = attr(pg_mar, "header").and_then(twips_to_pt) {
            setup.header_pt = round2(v);
        }
        if let Some(v) = attr(pg_mar, "footer").and_then(twips_to_pt) {
            setup.footer_pt = round2(v);
        }
    }

    if let Some(cols) = child(sect_pr, "cols") {
        if let Some(n) = attr(cols, "num").and_then(|v| v.parse::<u32>().ok()) {
            setup.columns = n.max(1);
        }
        if let Some(sp) = attr(cols, "space").and_then(twips_to_pt) {
            setup.column_space_pt = Some(round2(sp));
        }
    }

    if let Some(tp) = child(sect_pr, "titlePg") {
        setup.different_first_page = parse_ooxml_bool(tp);
    }

    for node in sect_pr.children().filter(|n| n.is_element()) {
        match node.tag_name().name() {
            "headerReference" => {
                if let Some(hf) = parse_header_footer_ref(node, doc_rels, ctx) {
                    setup.headers.push(hf);
                }
            }
            "footerReference" => {
                if let Some(hf) = parse_header_footer_ref(node, doc_rels, ctx) {
                    setup.footers.push(hf);
                }
            }
            _ => {}
        }
    }

    setup
}

pub fn handle_paragraph_sect_pr(
    ppr: Option<Node<'_, '_>>,
    rels: &HashMap<String, Relationship>,
    ctx: &mut ParseContext<'_>,
    out_blocks: &mut Vec<Block>,
    out_sections: &mut Vec<SectionSetup>,
) {
    if let Some(sect_pr) = ppr.and_then(|n| child(n, "sectPr")) {
        let idx = out_sections.len() + 1;
        out_sections.push(parse_sect_pr(sect_pr, idx, rels, ctx));
        out_blocks.push(Block::SectionBreak {
            section_index: idx + 1,
        });
    }
}

fn parse_header_footer_ref(
    ref_node: Node<'_, '_>,
    doc_rels: &HashMap<String, Relationship>,
    ctx: &mut ParseContext<'_>,
) -> Option<HeaderFooter> {
    let rid = attr(ref_node, "id")?;
    let variant = attr(ref_node, "type")
        .map(HeaderFooterVariant::from_raw)
        .unwrap_or(HeaderFooterVariant::Default);
    let rel = doc_rels.get(rid)?;
    let xml = ctx.pkg.read_text(&rel.target)?;
    let doc = roxmltree::Document::parse(xml).ok()?;
    let part_rels = ctx.pkg.read_rels_for_part(&rel.target);

    let mut blocks = Vec::new();
    let mut dummy_sections = Vec::new();
    parse_block_container(
        doc.root_element(),
        &part_rels,
        ctx,
        &mut blocks,
        &mut dummy_sections,
    );

    let mut has_page_number = false;
    let mut has_total_pages = false;
    for b in &blocks {
        check_page_fields_in_block(b, &mut has_page_number, &mut has_total_pages);
    }
    let summary = blocks
        .iter()
        .map(Block::plain_text)
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>()
        .join(" | ");

    if summary.is_empty() && !has_page_number && !has_total_pages && blocks.is_empty() {
        return None;
    }

    Some(HeaderFooter {
        variant,
        text_summary: summary,
        has_page_number,
        has_total_pages,
        blocks,
    })
}

fn check_page_fields_in_block(block: &Block, has_page: &mut bool, has_total: &mut bool) {
    let check_inlines = |inlines: &[Inline], hp: &mut bool, ht: &mut bool| {
        for i in inlines {
            if let Inline::Field { field_kind, .. } = i {
                match field_kind {
                    FieldKind::PageNumber => *hp = true,
                    FieldKind::TotalPages => *ht = true,
                    _ => {}
                }
            }
        }
    };
    match block {
        Block::Heading { inlines, .. }
        | Block::Paragraph { inlines, .. }
        | Block::ListItem { inlines, .. } => check_inlines(inlines, has_page, has_total),
        Block::Table(t) => {
            for r in &t.rows {
                for c in &r.cells {
                    for b in &c.blocks {
                        check_page_fields_in_block(b, has_page, has_total);
                    }
                }
            }
        }
        _ => {}
    }
}
