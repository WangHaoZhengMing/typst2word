//! `par` -> `BlockNode::Paragraph`.

mod indent;
mod metrics;
mod unwrap;

use typst::foundations::{Packed, Smart};
use typst::introspection::Location;
use typst::model::{Linebreaks, ParElem};

use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use ir::{
    BlockNode, HAlignIr, InlineNode, LinebreaksIr, LocaleIr, ParagraphStyleIr, SemanticRoleIr,
    TextDirIr,
};

impl<'a> ExtractorContext<'a> {
    /// `ParElem` -> `BlockNode::Paragraph` (or a CeTZ canvas / block-structured `#box(...)` if the paragraph only wraps one).
    pub(crate) fn extract_paragraph_block(
        &mut self,
        par: &Packed<ParElem>,
        loc: Location,
        children: &[TreeNode],
        blocks: &mut Vec<BlockNode>,
        list_level: usize,
        inherited_align: HAlignIr,
    ) {
        // Check if this paragraph is actually just a wrapper around a single CeTZ canvas or block-structured `#box(...)`!
        if let Some((unwrapped, eff_align)) = Self::unwrap_single_par_child(children, inherited_align) {
            match unwrapped {
                TreeNode::Group {
                    group,
                    pos: gpos,
                    children: gchildren,
                } => {
                    if Self::is_cetz_group_nodes(gchildren)
                        || Self::is_vector_canvas_group(group, gchildren)
                    {
                        if let Some(canvas) = self.extract_cetz_canvas(
                            gchildren,
                            Some(group.frame.size()),
                            eff_align,
                        ) {
                            self.report.cetz_canvases_count += 1;
                            blocks.push(BlockNode::CetzCanvas(canvas));
                            return;
                        }
                    }
                    if Self::is_block_structured_box_group(gchildren) {
                        if let Some(styled_box) = self.try_extract_styled_container_group(
                            group,
                            *gpos,
                            gchildren,
                            list_level,
                            eff_align,
                        ) {
                            blocks.push(styled_box);
                            return;
                        }
                        if Self::contains_block_layout_elem(gchildren) {
                            self.extract_block_from_node(unwrapped, blocks, list_level, eff_align);
                            return;
                        }
                    }
                }
                TreeNode::Element {
                    elem,
                    loc: eloc,
                    pos: epos,
                    children: echildren,
                } if elem.is::<typst::layout::BoxElem>()
                    && Self::is_block_structured_box_group(echildren) =>
                {
                    if let Some(styled_box) = self.try_extract_styled_container_nodes(
                        None,
                        elem.span(),
                        Some(*eloc),
                        false,
                        false,
                        *epos,
                        echildren,
                        list_level,
                        eff_align,
                        None,
                    ) {
                        blocks.push(styled_box);
                        return;
                    }
                    if Self::contains_block_layout_elem(echildren) {
                        let inner =
                            self.extract_blocks_from_nodes(echildren, list_level, eff_align);
                        blocks.extend(inner);
                        return;
                    }
                }
                _ => {}
            }
        }

        let mut content = self.extract_inlines_flat(children);
        if content.is_empty() {
            return;
        }

        let chain = self.scoped_style_chain(Some(loc));
        let default_font_pt =
            Self::resolve_length_pt(chain.get(typst::text::TextElem::size).0, 11.0);
        let base_font_pt = ir::dominant_inline_font_size_pt(&content, default_font_pt).max(6.0);

        let par_em_pt = if base_font_pt >= 15.0 {
            default_font_pt
        } else {
            base_font_pt
        };
        let line_leading_pt = Self::resolve_length_pt(par.leading.get(chain), par_em_pt);
        let (explicit_top_edge_pt, explicit_line_step_pt) = self
            .resolve_explicit_text_edge_metrics(children, Some(loc), par_em_pt, line_leading_pt);
        let leading_pt = Self::resolve_length_pt(par.leading.get(chain), default_font_pt);
        let spacing_pt = Self::resolve_length_pt(par.spacing.get(chain), default_font_pt);
        let ends_with_explicit_linebreak = matches!(content.last(), Some(InlineNode::LineBreak));

        let fl_indent_cfg = par.first_line_indent.get(chain);
        let mut first_line_indent_pt =
            Self::resolve_length_pt(fl_indent_cfg.amount(), base_font_pt);
        if first_line_indent_pt > 0.5
            && !fl_indent_cfg.all()
            && !matches!(blocks.last(), Some(BlockNode::Paragraph { .. }))
        {
            let (vis_first, _) = Self::infer_paragraph_line_indents(children);
            if vis_first <= 2.0 {
                first_line_indent_pt = 0.0;
            }
        }
        let hanging_indent_pt =
            Self::resolve_length_pt(par.hanging_indent.get(chain), base_font_pt);

        // Honor `#align(center/right)[#block(...)[...]]` in `StyleChain` even when an enclosing
        // auto-width `Group` shrinks tightly around the text (`width >= 0.85 * gw`).
        let (style_align, _) =
            Self::alignment_to_ir(Smart::Custom(chain.get(typst::layout::AlignElem::alignment)));
        let eff_inherited_align = if style_align != HAlignIr::Left {
            style_align
        } else {
            inherited_align
        };
        let base_align = if let Some(explicit) = Self::find_explicit_align_elem(children) {
            explicit
        } else if eff_inherited_align != HAlignIr::Left {
            eff_inherited_align
        } else {
            self.infer_node_halign(children).unwrap_or(HAlignIr::Left)
        };
        let align = if base_align == HAlignIr::Left && par.justify.get(chain) {
            HAlignIr::Justify
        } else {
            base_align
        };

        let (first_line_indent_pt, hanging_indent_pt, left_indent_pt, right_indent_pt) = self
            .resolve_paragraph_indents(
                align,
                list_level,
                first_line_indent_pt,
                hanging_indent_pt,
                children,
                &mut content,
            );

        let linebreaks = match par.linebreaks.get(chain) {
            Smart::Custom(Linebreaks::Optimized) => LinebreaksIr::Optimized,
            Smart::Custom(Linebreaks::Simple) => LinebreaksIr::Simple,
            Smart::Auto => LinebreaksIr::Auto,
        };
        let justify = par.justify.get(chain);
        let lang = chain.get(typst::text::TextElem::lang);
        let region = chain.get(typst::text::TextElem::region);
        let locale = (lang.as_str() != "en" || region.is_some())
            .then(|| LocaleIr::new(lang.as_str(), region.map(|r| r.as_str().to_string())));
        let dir = (chain.resolve(typst::text::TextElem::dir) == typst::layout::Dir::RTL)
            .then_some(TextDirIr::Rtl);

        let style = ParagraphStyleIr {
            align,
            first_line_indent_pt,
            hanging_indent_pt,
            left_indent_pt,
            right_indent_pt,
            space_after_pt: (spacing_pt - leading_pt).max(0.0),
            line_spacing_pt: Some(line_leading_pt),
            linebreaks,
            justify,
            ends_with_explicit_linebreak,
            resolved_font_size_pt: Some(base_font_pt),
            resolved_default_font_size_pt: Some(default_font_pt),
            resolved_par_spacing_pt: Some(spacing_pt),
            resolved_par_leading_pt: Some(leading_pt),
            explicit_top_edge_pt,
            locale,
            dir,
            ..Default::default()
        };

        let id = self.alloc_node_with_fragments(
            par.span(),
            Some(loc),
            Some(SemanticRoleIr::Paragraph),
            children,
        );
        let mut para_lines = self.collect_paragraph_line_metrics(id, children, base_font_pt);
        if let Some(step_pt) = explicit_line_step_pt
            && let Some(ref mut pl) = para_lines
            && pl.uniform_baseline_step_pt.is_none()
        {
            pl.uniform_baseline_step_pt = Some(step_pt);
        }
        if let Some(para_lines) = para_lines {
            self.layout
                .reference_layout
                .entry(id)
                .or_default()
                .paragraph_lines = Some(para_lines);
        }
        self.record_inline_shape_line_contexts(children, &content, base_font_pt);
        self.report.paragraphs_count += 1;
        blocks.push(BlockNode::Paragraph {
            id,
            content,
            style,
            bookmark: self.anchors.bookmarks.get(&loc).cloned(),
        });
    }
}
