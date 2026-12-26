//! Paragraph, run, field state machine, hyperlink, and track-changes parser (`<w:p>`).

use std::collections::HashMap;

use roxmltree::Node;

use crate::core::units::round2;
use crate::ir::{
    Block, FieldKind, Inline, MathNode, RunStyle, SectionSetup, inlines_plain_text,
};
use crate::ooxml::Relationship;
use crate::ooxml::xml::{attr, child, collect_plain_text_from_subtree};

use super::context::ParseContext;
use super::embedded::parse_drawing_or_pict;
use super::omml::parse_omml;
use super::section::handle_paragraph_sect_pr;

#[derive(Default)]
struct FieldState {
    depth: usize,
    in_result: bool,
    instruction: String,
    result_text: String,
}

struct ParagraphParser<'a, 'b> {
    ctx: &'b mut ParseContext<'a>,
    rels: &'b HashMap<String, Relationship>,
    para_style_id: Option<&'b str>,
    para_rpr: Option<&'b RunStyle>,
    inlines: Vec<Inline>,
    bookmarks: Vec<String>,
    extra_blocks: Vec<Block>,
    has_page_break: bool,
    standalone_omath_para: Option<MathNode>,
    field_state: FieldState,
}

pub fn parse_paragraph(
    p: Node<'_, '_>,
    rels: &HashMap<String, Relationship>,
    ctx: &mut ParseContext<'_>,
    out_blocks: &mut Vec<Block>,
    out_sections: &mut Vec<SectionSetup>,
) {
    let ppr = child(p, "pPr");
    let style_id = ppr
        .and_then(|n| child(n, "pStyle"))
        .and_then(|n| attr(n, "val"))
        .map(str::to_string);
    let style_name = style_id
        .as_deref()
        .and_then(|id| ctx.resolver.style_name(id))
        .map(str::to_string);

    let direct_ppr = ppr.map(|n| ctx.resolver.parse_ppr(n));
    let resolved_ppr = ctx
        .resolver
        .resolve_para(style_id.as_deref(), direct_ppr.as_ref());
    let para_rpr = ppr
        .and_then(|n| child(n, "rPr"))
        .map(|n| ctx.resolver.parse_rpr(n));

    if resolved_ppr.page_break_before == Some(true) {
        out_blocks.push(Block::PageBreak);
    }

    let mut parser = ParagraphParser {
        ctx,
        rels,
        para_style_id: style_id.as_deref(),
        para_rpr: para_rpr.as_ref(),
        inlines: Vec::new(),
        bookmarks: Vec::new(),
        extra_blocks: Vec::new(),
        has_page_break: false,
        standalone_omath_para: None,
        field_state: FieldState::default(),
    };
    parser.visit_children(p);

    let inlines = parser.inlines;
    let bookmarks = parser.bookmarks;
    let extra_blocks = parser.extra_blocks;
    let has_page_break = parser.has_page_break;
    let standalone_omath_para = parser.standalone_omath_para;

    // Emit standalone display equation if the paragraph only wraps <m:oMathPara>
    if let Some(ast) = standalone_omath_para
        && inlines_plain_text(&inlines).trim().is_empty()
    {
        out_blocks.push(Block::EquationBlock {
            ast,
            typst_math: String::new(),
            bookmarks,
        });
        out_blocks.extend(extra_blocks);
        if has_page_break {
            out_blocks.push(Block::PageBreak);
        }
        handle_paragraph_sect_pr(ppr, rels, ctx, out_blocks, out_sections);
        return;
    }

    let is_effectively_empty = inlines.is_empty()
        || inlines.iter().all(|i| match i {
            Inline::Text { text, .. } => text.trim().is_empty(),
            Inline::Tab | Inline::LineBreak => true,
            _ => false,
        });

    if is_effectively_empty {
        let mut emitted_other = false;
        if resolved_ppr.has_bottom_border == Some(true) {
            out_blocks.push(Block::HorizontalRule);
            emitted_other = true;
        }
        if !extra_blocks.is_empty() {
            out_blocks.extend(extra_blocks);
            emitted_other = true;
        }
        if has_page_break {
            out_blocks.push(Block::PageBreak);
            emitted_other = true;
        }
        let has_sect_break = ppr.and_then(|n| child(n, "sectPr")).is_some();
        if !emitted_other && !has_sect_break {
            let empty_run = ctx.resolver.resolve_run(
                style_id.as_deref(),
                None,
                para_rpr.as_ref(),
                None,
            );
            let font_sz = empty_run.size_pt.unwrap_or(10.5);
            let line_h = resolved_ppr.line_spacing_exact_pt.unwrap_or_else(|| {
                font_sz * 1.2 * resolved_ppr.line_spacing_mult.unwrap_or(1.0)
            });
            let extra_breaks = inlines
                .iter()
                .filter(|i| matches!(i, Inline::LineBreak))
                .count();
            let blank_lines = 1 + extra_breaks;
            let height_pt = round2(
                (line_h * blank_lines as f32
                    + resolved_ppr.space_before_pt.unwrap_or(0.0)
                    + resolved_ppr.space_after_pt.unwrap_or(0.0))
                .max(4.0),
            );
            out_blocks.push(Block::VerticalSpace {
                height_pt,
                blank_lines,
            });
        }
        handle_paragraph_sect_pr(ppr, rels, ctx, out_blocks, out_sections);
        return;
    }

    if let Some(level) = ctx
        .resolver
        .detect_heading_level(style_id.as_deref(), &resolved_ppr)
    {
        let numbering_hint = resolved_ppr.num_id.as_deref().and_then(|nid| {
            let ilvl = resolved_ppr.num_ilvl.unwrap_or(0);
            ctx.resolver
                .lookup_numbering(nid, ilvl)
                .map(|l| format!("{} ({})", l.lvl_text, l.num_fmt))
        });
        out_blocks.push(Block::Heading {
            level,
            style_id,
            style_name,
            numbering_hint,
            p_style: resolved_ppr,
            inlines,
            bookmarks,
        });
    } else if let Some(num_id) = resolved_ppr.num_id.clone() {
        let ilvl = resolved_ppr.num_ilvl.unwrap_or(0);
        let (ordered, num_format, level_text) =
            if let Some(lvl) = ctx.resolver.lookup_numbering(&num_id, ilvl) {
                (lvl.is_ordered(), lvl.num_fmt.clone(), lvl.lvl_text.clone())
            } else {
                (false, "bullet".to_string(), "•".to_string())
            };
        out_blocks.push(Block::ListItem {
            ordered,
            level: ilvl,
            num_format,
            level_text,
            p_style: resolved_ppr,
            inlines,
        });
    } else {
        out_blocks.push(Block::Paragraph {
            style_id,
            style_name,
            p_style: resolved_ppr,
            inlines,
            bookmarks,
        });
    }

    out_blocks.extend(extra_blocks);
    if has_page_break {
        out_blocks.push(Block::PageBreak);
    }
    handle_paragraph_sect_pr(ppr, rels, ctx, out_blocks, out_sections);
}

impl<'a, 'b> ParagraphParser<'a, 'b> {
    fn visit_children(&mut self, parent: Node<'_, '_>) {
        for node in parent.children().filter(|n| n.is_element()) {
            match node.tag_name().name() {
                "pPr" => {}
                "bookmarkStart" => {
                    if let Some(name) = attr(node, "name")
                        && !name.starts_with('_')
                    {
                        self.bookmarks.push(name.to_string());
                    }
                }
                "r" => self.visit_run(node),
                "hyperlink" => self.visit_hyperlink(node),
                "fldSimple" => {
                    let instr = attr(node, "instr").unwrap_or("").trim().to_string();
                    let field_kind = classify_field(&instr);
                    let display = collect_plain_text_from_subtree(node);
                    self.inlines.push(Inline::Field {
                        instruction: instr,
                        field_kind,
                        display_text: display,
                    });
                }
                "ins" => {
                    self.ctx.tracked_insertions += 1;
                    self.visit_children(node);
                }
                "del" => {
                    self.ctx.tracked_deletions += 1;
                }
                "sdt" => {
                    if let Some(content) = child(node, "sdtContent") {
                        self.visit_children(content);
                    }
                }
                "smartTag" => self.visit_children(node),
                "oMathPara" => {
                    let ast = parse_omml(node);
                    if !ast.is_empty() {
                        self.standalone_omath_para = Some(ast);
                    }
                }
                "oMath" => {
                    let ast = parse_omml(node);
                    if !ast.is_empty() {
                        self.inlines.push(Inline::InlineMath {
                            ast,
                            typst_math: String::new(),
                        });
                    }
                }
                "AlternateContent" => {
                    if let Some(branch) =
                        child(node, "Choice").or_else(|| child(node, "Fallback"))
                    {
                        self.visit_children(branch);
                    }
                }
                _ => {}
            }
        }
    }

    fn visit_hyperlink(&mut self, node: Node<'_, '_>) {
        let (target, internal) = if let Some(rid) = attr(node, "id")
            && let Some(rel) = self.rels.get(rid)
        {
            (rel.target.clone(), !rel.external)
        } else if let Some(anchor) = attr(node, "anchor") {
            (anchor.to_string(), true)
        } else {
            (String::new(), true)
        };

        let saved = std::mem::take(&mut self.inlines);
        self.visit_children(node);
        let link_runs = std::mem::replace(&mut self.inlines, saved);

        if !link_runs.is_empty() {
            if target.is_empty() {
                self.inlines.extend(link_runs);
            } else {
                self.inlines.push(Inline::Link {
                    target,
                    internal,
                    runs: link_runs,
                });
            }
        }
    }

    fn visit_run(&mut self, r: Node<'_, '_>) {
        let rpr = child(r, "rPr");
        let char_style_id = rpr
            .and_then(|n| child(n, "rStyle"))
            .and_then(|n| attr(n, "val"));
        let direct_rpr = rpr.map(|n| self.ctx.resolver.parse_rpr(n));
        let resolved_style = self.ctx.resolver.resolve_run(
            self.para_style_id,
            char_style_id,
            self.para_rpr,
            direct_rpr.as_ref(),
        );

        for node in r.children().filter(|n| n.is_element()) {
            match node.tag_name().name() {
                "rPr" => {}
                "fldChar" => self.handle_fld_char(node, &resolved_style),
                "instrText" => {
                    if self.field_state.depth > 0
                        && !self.field_state.in_result
                        && let Some(t) = node.text()
                    {
                        self.field_state.instruction.push_str(t);
                    }
                }
                "t" => {
                    if let Some(t) = node.text() {
                        if self.field_state.depth > 0 {
                            if self.field_state.in_result {
                                self.field_state.result_text.push_str(t);
                            }
                        } else if !t.is_empty() {
                            self.inlines.push(Inline::Text {
                                text: t.to_string(),
                                style: resolved_style.clone(),
                            });
                        }
                    }
                }
                "tab" => {
                    if self.field_state.depth == 0 {
                        self.inlines.push(Inline::Tab);
                    } else if self.field_state.in_result {
                        self.field_state.result_text.push('\t');
                    }
                }
                "br" => {
                    if attr(node, "type") == Some("page") {
                        self.has_page_break = true;
                    } else if self.field_state.depth == 0 {
                        self.inlines.push(Inline::LineBreak);
                    }
                }
                "cr" => {
                    if self.field_state.depth == 0 {
                        self.inlines.push(Inline::LineBreak);
                    }
                }
                "footnoteReference" => {
                    if let Some(id) = attr(node, "id") {
                        let body_text = self
                            .ctx
                            .footnotes
                            .get(id)
                            .map(|f| f.text.clone())
                            .unwrap_or_default();
                        if !body_text.is_empty() {
                            self.inlines.push(Inline::FootnoteRef {
                                id: id.to_string(),
                                body_text,
                            });
                        }
                    }
                }
                "endnoteReference" => {
                    if let Some(id) = attr(node, "id") {
                        let body_text = self
                            .ctx
                            .endnotes
                            .get(id)
                            .map(|f| f.text.clone())
                            .unwrap_or_default();
                        if !body_text.is_empty() {
                            self.inlines.push(Inline::FootnoteRef {
                                id: format!("en-{id}"),
                                body_text,
                            });
                        }
                    }
                }
                "drawing" | "pict" => {
                    parse_drawing_or_pict(
                        node,
                        self.rels,
                        self.ctx,
                        &mut self.inlines,
                        &mut self.extra_blocks,
                    );
                }
                "AlternateContent" => {
                    if let Some(branch) =
                        child(node, "Choice").or_else(|| child(node, "Fallback"))
                    {
                        for sub in branch.children().filter(|n| n.is_element()) {
                            if matches!(sub.tag_name().name(), "drawing" | "pict") {
                                parse_drawing_or_pict(
                                    sub,
                                    self.rels,
                                    self.ctx,
                                    &mut self.inlines,
                                    &mut self.extra_blocks,
                                );
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn handle_fld_char(&mut self, node: Node<'_, '_>, resolved_style: &RunStyle) {
        match attr(node, "fldCharType") {
            Some("begin") => {
                if self.field_state.depth == 0 {
                    self.field_state.in_result = false;
                    self.field_state.instruction.clear();
                    self.field_state.result_text.clear();
                }
                self.field_state.depth += 1;
            }
            Some("separate") => {
                if self.field_state.depth == 1 {
                    self.field_state.in_result = true;
                }
            }
            Some("end") if self.field_state.depth > 0 => {
                self.field_state.depth -= 1;
                if self.field_state.depth == 0 {
                    let instr = self.field_state.instruction.trim().to_string();
                    let kind = classify_field(&instr);
                    let display = std::mem::take(&mut self.field_state.result_text);
                    if kind == FieldKind::Hyperlink {
                        if let Some(url) = extract_hyperlink_url(&instr) {
                            self.inlines.push(Inline::Link {
                                target: url,
                                internal: false,
                                runs: vec![Inline::Text {
                                    text: if display.is_empty() {
                                        instr.clone()
                                    } else {
                                        display
                                    },
                                    style: resolved_style.clone(),
                                }],
                            });
                        } else if !display.is_empty() {
                            self.inlines.push(Inline::Text {
                                text: display,
                                style: resolved_style.clone(),
                            });
                        }
                    } else if !instr.is_empty() {
                        self.inlines.push(Inline::Field {
                            instruction: instr,
                            field_kind: kind,
                            display_text: display,
                        });
                    }
                    self.field_state.in_result = false;
                    self.field_state.instruction.clear();
                }
            }
            _ => {}
        }
    }
}

fn classify_field(instr: &str) -> FieldKind {
    let first = instr
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    match first.as_str() {
        "PAGE" => FieldKind::PageNumber,
        "NUMPAGES" | "SECTIONPAGES" => FieldKind::TotalPages,
        "REF" => FieldKind::CrossRef,
        "PAGEREF" => FieldKind::PageRef,
        "STYLEREF" => FieldKind::StyleRef,
        "TOC" => FieldKind::Toc,
        "HYPERLINK" => FieldKind::Hyperlink,
        _ => FieldKind::Other,
    }
}

fn extract_hyperlink_url(instr: &str) -> Option<String> {
    let start = instr.find('"')?;
    let rest = &instr[start + 1..];
    let end = rest.find('"')?;
    let url = rest[..end].trim();
    if url.is_empty() {
        None
    } else {
        Some(url.to_string())
    }
}
