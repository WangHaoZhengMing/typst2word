//! `outline` -> TOC paragraphs with dot leaders and internal hyperlinks.

use std::fmt::Write as _;

use crate::writer::DocxWriter;
use crate::xml::escape_xml;
use word_construct::model::{InlineNode, OutlineEntryIr, TextRunIr};
use word_construct::units::pt_to_dxa;

impl<'a> DocxWriter<'a> {
    pub(crate) fn render_outline(
        &mut self,
        title: Option<&[InlineNode]>,
        entries: &[OutlineEntryIr],
        heading_depth: Option<usize>,
        collapse_before: bool,
        out: &mut String,
    ) {
        if let Some(t) = title {
            self.unlisted_styles.insert(1);
            let before = if collapse_before { 0 } else { 120 };
            let title_line_dxa =
                self.doc
                    .resolve_paragraph_line_dxa(word_construct::model::NodeId::UNSET, t, None);
            let _ = write!(
                out,
                r#"<w:p><w:pPr><w:pStyle w:val="UnlistedHeading1"/><w:spacing w:before="{before}" w:after="0" w:line="{title_line_dxa}" w:lineRule="auto"/></w:pPr>"#,
            );
            self.render_inlines(t, out);
            out.push_str("</w:p>");
        }
        if heading_depth.is_none() && !entries.is_empty() {
            self.fallbacks.static_outline = true;
        }
        let content_w_pt = (self.current_setup.width_pt
            - self.current_setup.margin_left_pt
            - self.current_setup.margin_right_pt)
            .max(120.0);
        let tab_pos = pt_to_dxa(content_w_pt);
        let num_entries = entries.len();
        // Wrap the original, fully formatted paragraphs as the field result.
        // No dirty flag: opening the document must not immediately re-typeset it.
        let begin = heading_depth.map(|depth| format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-{}" \h \z </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
            depth.clamp(1, 9)
        ));
        const END: &str = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
        if entries.is_empty()
            && let Some(start) = &begin
        {
            let _ = write!(
                out,
                r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="20" w:lineRule="exact"/></w:pPr>{start}{END}</w:p>"#
            );
        }
        for (idx, entry) in entries.iter().enumerate() {
            let indent = entry
                .indent_pt
                .map(pt_to_dxa)
                .unwrap_or_else(|| (entry.level.saturating_sub(1)) as i64 * 250);
            // Calibrate `w:line` from the entry's font metrics (`WordLineBox`) and Typst
            // `par.leading` / `line_step_pt` with zero artificial inter-entry padding so TOC row pitch matches.
            let line_dxa = self.doc.resolve_outline_line_dxa(entry);
            let after = if idx + 1 == num_entries { 80 } else { 0 };
            let _ = write!(
                out,
                r#"<w:p><w:pPr><w:tabs><w:tab w:val="right" w:leader="dot" w:pos="{tab_pos}"/></w:tabs><w:ind w:left="{indent}"/><w:spacing w:before="0" w:after="{after}" w:line="{line_dxa}" w:lineRule="auto"/></w:pPr>"#
            );
            if idx == 0
                && let Some(start) = &begin
            {
                out.push_str(start);
            }
            let page_run = TextRunIr {
                text: entry.page.clone(),
                font_size_pt: Some(11.0),
                ..Default::default()
            };
            let render_tab = |out: &mut String| {
                out.push_str("<w:r>");
                // A TOC field can reset the tab's font to the default body
                // font. Inherit the title font so the leader pitch stays put.
                if begin.is_some()
                    && let Some(InlineNode::Text(run)) = entry.title.last()
                {
                    let tab = TextRunIr {
                        font_family: run.font_family.clone(),
                        font_size_pt: run.font_size_pt,
                        ..Default::default()
                    };
                    crate::inlines::text::render_text_run_rpr_xml(&tab, None, out);
                }
                out.push_str("<w:tab/></w:r>");
            };
            if let Some(bm) = &entry.target_bookmark {
                let _ = write!(
                    out,
                    r#"<w:hyperlink w:anchor="{}" w:history="1">"#,
                    escape_xml(bm)
                );
                self.render_inlines(&entry.title, out);
                render_tab(out);
                if !entry.page_inlines.is_empty() {
                    self.render_inlines(&entry.page_inlines, out);
                } else {
                    self.render_inline(
                        &InlineNode::Field {
                            kind: word_construct::model::FieldKindIr::PageRef {
                                bookmark: bm.clone(),
                            },
                            format: None,
                            content: vec![InlineNode::Text(page_run.clone())],
                        },
                        out,
                    );
                }
                out.push_str("</w:hyperlink>");
            } else {
                self.render_inlines(&entry.title, out);
                render_tab(out);
                if !entry.page_inlines.is_empty() {
                    self.render_inlines(&entry.page_inlines, out);
                } else {
                    self.render_text_run(&page_run, out);
                }
            }
            if idx + 1 == num_entries && begin.is_some() {
                out.push_str(END);
            }
            out.push_str("</w:p>");
        }
    }
}
