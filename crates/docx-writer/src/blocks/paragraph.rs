//! `par` -> `ParagraphConstruct` -> `<w:p>` with spacing and indentation.

use std::fmt::Write as _;

use word_construct::paragraph::{
    ParagraphConstruct, ParagraphIndentationConstruct, ParagraphInlineConstruct,
};
use crate::inlines::text::render_text_run_xml_with_spacing_trimmed;
use crate::writer::DocxWriter;
use word_construct::model::{InlineNode, NodeId, ParagraphStyleIr};

impl<'a> DocxWriter<'a> {
    /// `BlockNode::Paragraph` -> `<w:p>` with spacing / indentation.
    pub(crate) fn render_paragraph(
        &mut self,
        id: NodeId,
        content: &[InlineNode],
        style: &ParagraphStyleIr,
        bookmark: Option<&str>,
        out: &mut String,
    ) {
        self.render_paragraph_with_keep_next(id, content, style, bookmark, false, out);
    }

    pub(crate) fn render_paragraph_with_keep_next(
        &mut self,
        id: NodeId,
        content: &[InlineNode],
        style: &ParagraphStyleIr,
        bookmark: Option<&str>,
        keep_with_next: bool,
        out: &mut String,
    ) {
        let avail_w_dxa = self
            .active_cell_width_pt
            .map(word_construct::units::pt_to_dxa)
            .unwrap_or_else(|| self.content_width_dxa());
        let line_dxa = self
            .doc
            .resolve_paragraph_line_dxa(id, content, style.line_spacing_pt);
        let construct = ParagraphConstruct::solve_with_line_dxa(
            content,
            style,
            avail_w_dxa,
            keep_with_next,
            line_dxa,
        );
        out.push_str("<w:p><w:pPr>");
        if construct.keep_with_next {
            out.push_str("<w:keepNext/>");
        }
        if construct.keep_lines {
            out.push_str("<w:keepLines/>");
        }
        Self::render_jc(construct.align, out);
        if let Some(tab_pos) = construct.right_tab_stop_dxa {
            let leader_attr = match construct.right_tab_leader {
                word_construct::model::TabLeaderIr::None => "",
                word_construct::model::TabLeaderIr::Dot => r#" w:leader="dot""#,
                word_construct::model::TabLeaderIr::MiddleDot => r#" w:leader="middleDot""#,
                word_construct::model::TabLeaderIr::Hyphen => r#" w:leader="hyphen""#,
                word_construct::model::TabLeaderIr::Underscore => r#" w:leader="underscore""#,
            };
            let _ = write!(
                out,
                r#"<w:tabs><w:tab w:val="right"{leader_attr} w:pos="{tab_pos}"/></w:tabs>"#
            );
        }
        if construct.rtl {
            out.push_str("<w:bidi/>");
        }
        let line_rule = if construct.line_rule_exact {
            "exact"
        } else {
            "auto"
        };
        let _ = write!(
            out,
            r#"<w:spacing w:before="{}" w:after="{}" w:line="{}" w:lineRule="{line_rule}"/>"#,
            construct.before_dxa, construct.after_dxa, construct.line_dxa
        );
        match construct.indentation {
            ParagraphIndentationConstruct::None => {}
            ParagraphIndentationConstruct::Hanging {
                left_dxa,
                right_dxa,
                hanging_dxa,
            } => {
                let _ = write!(
                    out,
                    r#"<w:ind w:left="{left_dxa}" w:right="{right_dxa}" w:hanging="{hanging_dxa}"/>"#
                );
            }
            ParagraphIndentationConstruct::FirstLine {
                left_dxa,
                right_dxa,
                first_line_dxa,
            } => {
                let _ = write!(
                    out,
                    r#"<w:ind w:left="{left_dxa}" w:right="{right_dxa}" w:firstLine="{first_line_dxa}"/>"#
                );
            }
            ParagraphIndentationConstruct::LeftRightOnly {
                left_dxa,
                right_dxa,
            } => {
                let _ = write!(out, r#"<w:ind w:left="{left_dxa}" w:right="{right_dxa}"/>"#);
            }
        }
        if let Some(sz_val) = construct.mark_rpr_sz_half_pt {
            let _ = write!(
                out,
                r#"<w:rPr><w:sz w:val="{sz_val}"/><w:szCs w:val="{sz_val}"/></w:rPr>"#
            );
        }
        out.push_str("</w:pPr>");
        let bm_id = bookmark.map(|bm| self.emit_bookmark_start(bm, out));
        let prev_right_tab = self.in_right_tab_paragraph;
        self.in_right_tab_paragraph = construct.convert_wide_hspace_to_tab;
        if let Some(solved_inlines) =
            ParagraphConstruct::solve_inlines(content, style, avail_w_dxa)
        {
            for (i, item) in solved_inlines.iter().enumerate() {
                let next_continues_tracking = match solved_inlines.get(i + 1) {
                    Some(ParagraphInlineConstruct::AdjustedText { run: next, .. })
                    | Some(ParagraphInlineConstruct::Passthrough(InlineNode::Text(next))) => {
                        next.tracking_pt.is_some_and(|t| t > 0.05)
                            && !next.text.starts_with(char::is_whitespace)
                    }
                    _ => false,
                };
                match item {
                    ParagraphInlineConstruct::Passthrough(InlineNode::Text(run)) => {
                        self.render_text_run_trimmed(run, !next_continues_tracking, out);
                    }
                    ParagraphInlineConstruct::Passthrough(inl) => self.render_inline(inl, out),
                    ParagraphInlineConstruct::AdjustedText {
                        run,
                        char_spacing_dxa,
                    } => render_text_run_xml_with_spacing_trimmed(
                        run,
                        *char_spacing_dxa,
                        !next_continues_tracking,
                        out,
                    ),
                }
            }
        } else {
            self.render_inlines(content, out);
        }
        self.in_right_tab_paragraph = prev_right_tab;
        if construct.needs_zwsp_for_inline_eq {
            // Prevent Microsoft Word from promoting a `<w:p>` containing only `<m:oMath>`
            // into centered Display Math Mode (`oMathPara` with +8pt vertical margin).
            if let Some(sz_val) = construct.mark_rpr_sz_half_pt {
                let _ = write!(
                    out,
                    r#"<w:r><w:rPr><w:sz w:val="{sz_val}"/><w:szCs w:val="{sz_val}"/></w:rPr><w:t>&#8203;</w:t></w:r>"#
                );
            } else {
                out.push_str("<w:r><w:t>&#8203;</w:t></w:r>");
            }
        }
        if let Some(id) = bm_id {
            Self::emit_bookmark_end(id, out);
        }
        out.push_str("</w:p>");
    }
}
