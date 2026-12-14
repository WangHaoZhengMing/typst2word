//! Block `equation` -> `EquationBlockConstruct` -> centered `<m:oMathPara>` or 3-column numbered row.

use std::fmt::Write as _;

use word_construct::equation::EquationBlockConstruct;
use crate::writer::DocxWriter;
use crate::math::render_equation_omml_with_font;
use word_construct::model::EquationIr;
use crate::xml::escape_xml;

impl<'a> DocxWriter<'a> {
    pub(crate) fn render_equation_block(&mut self, eq: &EquationIr, out: &mut String) {
        let (def_before, def_after) = EquationBlockConstruct::default_flow_spacing_dxa(eq);
        let before_dxa = self.doc.solved_before_dxa(eq.id).unwrap_or(def_before);
        let after_dxa = self.doc.solved_after_dxa(eq.id).unwrap_or(def_after);
        self.render_equation_block_with_layout(eq, before_dxa, after_dxa, 0, out);
    }

    pub(crate) fn render_equation_block_with_layout(
        &mut self,
        eq: &EquationIr,
        before_dxa: i64,
        after_dxa: i64,
        indent_left_dxa: usize,
        out: &mut String,
    ) {
        let page_content_w_pt = self.current_setup.width_pt
            - self.current_setup.margin_left_pt
            - self.current_setup.margin_right_pt;
        let construct = EquationBlockConstruct::solve(
            eq,
            page_content_w_pt,
            before_dxa,
            after_dxa,
            indent_left_dxa,
        );

        match construct {
            EquationBlockConstruct::NumberedThreeColumnRow {
                total_dxa,
                side_dxa,
                center_dxa,
                before_dxa,
                after_dxa,
                num_half_pts,
                number_text,
            } => {
                // In Word, `<m:oMathPara>` (display math mode) takes over its entire paragraph
                // and ignores sibling `<w:r>` runs or right tab stops. To preserve true Display Math
                // (`<m:oMathPara>`) horizontally centered at 50% of the page while displaying the
                // equation number `(1)` flush-right and vertically centered on the same line, emit
                // Word's standard 3-column borderless equation layout row (`[12% | 76% | 12%]`).
                let _ = write!(
                    out,
                    concat!(
                        r#"<w:tbl><w:tblPr>"#,
                        r#"<w:tblW w:w="{total_dxa}" w:type="dxa"/>"#,
                        r#"<w:tblBorders>"#,
                        r#"<w:top w:val="none" w:sz="0" w:space="0" w:color="auto"/>"#,
                        r#"<w:left w:val="none" w:sz="0" w:space="0" w:color="auto"/>"#,
                        r#"<w:bottom w:val="none" w:sz="0" w:space="0" w:color="auto"/>"#,
                        r#"<w:right w:val="none" w:sz="0" w:space="0" w:color="auto"/>"#,
                        r#"<w:insideH w:val="none" w:sz="0" w:space="0" w:color="auto"/>"#,
                        r#"<w:insideV w:val="none" w:sz="0" w:space="0" w:color="auto"/>"#,
                        r#"</w:tblBorders>"#,
                        r#"<w:tblCellMar>"#,
                        r#"<w:top w:w="0" w:type="dxa"/><w:left w:w="0" w:type="dxa"/>"#,
                        r#"<w:bottom w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/>"#,
                        r#"</w:tblCellMar>"#,
                        r#"</w:tblPr>"#,
                        r#"<w:tblGrid><w:gridCol w:w="{side_dxa}"/><w:gridCol w:w="{center_dxa}"/><w:gridCol w:w="{side_dxa}"/></w:tblGrid>"#,
                        r#"<w:tr><w:trPr><w:cantSplit/></w:trPr>"#,
                        r#"<w:tc><w:tcPr><w:tcW w:w="{side_dxa}" w:type="dxa"/><w:vAlign w:val="center"/></w:tcPr>"#,
                        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/><w:rPr><w:sz w:val="{num_half_pts}"/><w:szCs w:val="{num_half_pts}"/></w:rPr></w:pPr></w:p></w:tc>"#,
                        r#"<w:tc><w:tcPr><w:tcW w:w="{center_dxa}" w:type="dxa"/><w:vAlign w:val="center"/></w:tcPr>"#,
                        r#"<w:p><w:pPr><w:jc w:val="center"/><w:spacing w:before="{before_dxa}" w:after="{after_dxa}" w:line="240" w:lineRule="auto"/><w:rPr><w:sz w:val="{num_half_pts}"/><w:szCs w:val="{num_half_pts}"/></w:rPr></w:pPr>"#,
                    ),
                    total_dxa = total_dxa,
                    side_dxa = side_dxa,
                    center_dxa = center_dxa,
                    before_dxa = before_dxa,
                    after_dxa = after_dxa,
                    num_half_pts = num_half_pts,
                );
                let bm_id = eq
                    .bookmark
                    .as_ref()
                    .map(|bm| self.emit_bookmark_start(bm, out));
                out.push_str(
                    r#"<m:oMathPara><m:oMathParaPr><m:jc m:val="center"/></m:oMathParaPr>"#,
                );
                render_equation_omml_with_font(eq, self.doc.math_font_family.as_deref(), out);
                out.push_str("</m:oMathPara>");
                if let Some(id) = bm_id {
                    Self::emit_bookmark_end(id, out);
                }
                let _ = write!(
                    out,
                    concat!(
                        r#"</w:p></w:tc>"#,
                        r#"<w:tc><w:tcPr><w:tcW w:w="{side_dxa}" w:type="dxa"/><w:vAlign w:val="center"/></w:tcPr>"#,
                        r#"<w:p><w:pPr><w:jc w:val="right"/><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/><w:rPr><w:sz w:val="{num_half_pts}"/><w:szCs w:val="{num_half_pts}"/></w:rPr></w:pPr>"#,
                    ),
                    num_half_pts = num_half_pts,
                    side_dxa = side_dxa,
                );
                if eq.numbering_runs.is_empty() {
                    let _ = write!(out, r#"<w:r><w:rPr><w:sz w:val="{num_half_pts}"/><w:szCs w:val="{num_half_pts}"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r>"#, escape_xml(number_text));
                } else {
                    for run in &eq.numbering_runs {
                        self.render_text_run(run, out);
                    }
                }
                out.push_str("</w:p></w:tc></w:tr></w:tbl>");
            }
            EquationBlockConstruct::LeftNumberedTwoColumnRow {
                total_dxa,
                content_dxa,
                num_dxa,
                indent_left_dxa,
                before_dxa,
                after_dxa,
                num_half_pts,
                number_text,
            } => {
                let ind_xml = if indent_left_dxa > 0 {
                    format!(r#"<w:ind w:left="{indent_left_dxa}"/>"#)
                } else {
                    String::new()
                };
                let _ = write!(
                    out,
                    concat!(
                        r#"<w:tbl><w:tblPr>"#,
                        r#"<w:tblW w:w="{total_dxa}" w:type="dxa"/>"#,
                        r#"<w:tblBorders>"#,
                        r#"<w:top w:val="none" w:sz="0" w:space="0" w:color="auto"/>"#,
                        r#"<w:left w:val="none" w:sz="0" w:space="0" w:color="auto"/>"#,
                        r#"<w:bottom w:val="none" w:sz="0" w:space="0" w:color="auto"/>"#,
                        r#"<w:right w:val="none" w:sz="0" w:space="0" w:color="auto"/>"#,
                        r#"<w:insideH w:val="none" w:sz="0" w:space="0" w:color="auto"/>"#,
                        r#"<w:insideV w:val="none" w:sz="0" w:space="0" w:color="auto"/>"#,
                        r#"</w:tblBorders>"#,
                        r#"<w:tblCellMar>"#,
                        r#"<w:top w:w="0" w:type="dxa"/><w:left w:w="0" w:type="dxa"/>"#,
                        r#"<w:bottom w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/>"#,
                        r#"</w:tblCellMar>"#,
                        r#"</w:tblPr>"#,
                        r#"<w:tblGrid><w:gridCol w:w="{content_dxa}"/><w:gridCol w:w="{num_dxa}"/></w:tblGrid>"#,
                        r#"<w:tr><w:trPr><w:cantSplit/></w:trPr>"#,
                        r#"<w:tc><w:tcPr><w:tcW w:w="{content_dxa}" w:type="dxa"/><w:vAlign w:val="center"/></w:tcPr>"#,
                        r#"<w:p><w:pPr><w:jc w:val="left"/>{ind_xml}<w:spacing w:before="{before_dxa}" w:after="{after_dxa}" w:line="240" w:lineRule="auto"/><w:rPr><w:sz w:val="{num_half_pts}"/><w:szCs w:val="{num_half_pts}"/></w:rPr></w:pPr>"#,
                    ),
                    total_dxa = total_dxa,
                    content_dxa = content_dxa,
                    num_dxa = num_dxa,
                    ind_xml = ind_xml,
                    before_dxa = before_dxa,
                    after_dxa = after_dxa,
                    num_half_pts = num_half_pts,
                );
                let bm_id = eq
                    .bookmark
                    .as_ref()
                    .map(|bm| self.emit_bookmark_start(bm, out));
                out.push_str(
                    r#"<m:oMathPara><m:oMathParaPr><m:jc m:val="left"/></m:oMathParaPr>"#,
                );
                render_equation_omml_with_font(eq, self.doc.math_font_family.as_deref(), out);
                out.push_str("</m:oMathPara>");
                if let Some(id) = bm_id {
                    Self::emit_bookmark_end(id, out);
                }
                let _ = write!(
                    out,
                    concat!(
                        r#"</w:p></w:tc>"#,
                        r#"<w:tc><w:tcPr><w:tcW w:w="{num_dxa}" w:type="dxa"/><w:vAlign w:val="center"/></w:tcPr>"#,
                        r#"<w:p><w:pPr><w:jc w:val="right"/><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/><w:rPr><w:sz w:val="{num_half_pts}"/><w:szCs w:val="{num_half_pts}"/></w:rPr></w:pPr>"#,
                    ),
                    num_half_pts = num_half_pts,
                    num_dxa = num_dxa,
                );
                if eq.numbering_runs.is_empty() {
                    let _ = write!(out, r#"<w:r><w:rPr><w:sz w:val="{num_half_pts}"/><w:szCs w:val="{num_half_pts}"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r>"#, escape_xml(number_text));
                } else {
                    for run in &eq.numbering_runs {
                        self.render_text_run(run, out);
                    }
                }
                out.push_str("</w:p></w:tc></w:tr></w:tbl>");
            }
            EquationBlockConstruct::LeftDisplayParagraph {
                indent_left_dxa,
                before_dxa,
                after_dxa,
                mark_sz_half_pt,
            } => {
                out.push_str("<w:p><w:pPr>");
                if indent_left_dxa > 0 {
                    let _ = write!(out, r#"<w:ind w:left="{indent_left_dxa}"/>"#);
                }
                let _ = write!(
                    out,
                    r#"<w:jc w:val="left"/><w:spacing w:before="{before_dxa}" w:after="{after_dxa}" w:line="240" w:lineRule="auto"/><w:rPr><w:sz w:val="{mark_sz_half_pt}"/><w:szCs w:val="{mark_sz_half_pt}"/></w:rPr></w:pPr>"#
                );
                let bm_id = eq
                    .bookmark
                    .as_ref()
                    .map(|bm| self.emit_bookmark_start(bm, out));
                out.push_str(
                    r#"<m:oMathPara><m:oMathParaPr><m:jc m:val="left"/></m:oMathParaPr>"#,
                );
                render_equation_omml_with_font(eq, self.doc.math_font_family.as_deref(), out);
                out.push_str("</m:oMathPara>");
                if let Some(id) = bm_id {
                    Self::emit_bookmark_end(id, out);
                }
                out.push_str("</w:p>");
            }
            EquationBlockConstruct::CenteredDisplayParagraph {
                indent_left_dxa,
                before_dxa,
                after_dxa,
                mark_sz_half_pt,
            } => {
                out.push_str("<w:p><w:pPr>");
                if indent_left_dxa > 0 {
                    let _ = write!(out, r#"<w:ind w:left="{indent_left_dxa}"/>"#);
                }
                let _ = write!(
                    out,
                    r#"<w:jc w:val="center"/><w:spacing w:before="{before_dxa}" w:after="{after_dxa}" w:line="240" w:lineRule="auto"/><w:rPr><w:sz w:val="{mark_sz_half_pt}"/><w:szCs w:val="{mark_sz_half_pt}"/></w:rPr></w:pPr>"#
                );
                let bm_id = eq
                    .bookmark
                    .as_ref()
                    .map(|bm| self.emit_bookmark_start(bm, out));
                out.push_str(
                    r#"<m:oMathPara><m:oMathParaPr><m:jc m:val="center"/></m:oMathParaPr>"#,
                );
                render_equation_omml_with_font(eq, self.doc.math_font_family.as_deref(), out);
                out.push_str("</m:oMathPara>");
                if let Some(id) = bm_id {
                    Self::emit_bookmark_end(id, out);
                }
                out.push_str("</w:p>");
            }
        }
    }
}
