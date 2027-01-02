//! `title` / `heading` -> `BlockNode::Title` / `BlockNode::Heading`.

use std::ops::ControlFlow;

use typst::foundations::Packed;
use typst::introspection::Location;
use typst::layout::{BlockElem, BoxElem, HideElem, PagebreakElem, Point};
use typst::model::HeadingElem;
use typst::pdf::ArtifactElem;
use typst::syntax::Span;
use typst::visualize::{CurveItem, Geometry};

use crate::color::paint_to_hex;
use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use ir::{
    BlockNode, BordersIr, ContainerStyleIr, DashPatternIr, HAlignIr, InlineNode, SemanticRoleIr,
    SidesPtIr, StrokeIr, TextRunIr,
};

impl<'a> ExtractorContext<'a> {
    /// `TitleElem` -> `BlockNode::Title`.
    pub(crate) fn extract_title_block(
        &mut self,
        span: Span,
        loc: Location,
        children: &[TreeNode],
        blocks: &mut Vec<BlockNode>,
    ) {
        let id = self.alloc_node_with_fragments(
            span,
            Some(loc),
            Some(SemanticRoleIr::Title),
            children,
        );
        let align = self.infer_node_halign(children).unwrap_or(HAlignIr::Left);
        let content = self.extract_inlines_flat_with_bold(children, true);
        self.report.headings_count += 1;
        blocks.push(BlockNode::Title { id, content, align });
    }

    /// `HeadingElem` -> `BlockNode::Heading` (with numbering prefix, bookmark, and optional
    /// realized `#show heading: it => block(fill: ..., stroke: ...)[...]` dual-identity box style).
    pub(crate) fn extract_heading_block(
        &mut self,
        heading: &Packed<HeadingElem>,
        loc: Location,
        children: &[TreeNode],
        blocks: &mut Vec<BlockNode>,
        inherited_align: HAlignIr,
    ) {
        let (level, outlined, style_align, hanging_indent_pt) = {
            let chain = self.scoped_style_chain(Some(loc));
            let (ha, _) = Self::alignment_to_ir(typst::foundations::Smart::Custom(
                chain.get(typst::layout::AlignElem::alignment),
            ));
            let base_font_pt =
                Self::resolve_length_pt(chain.get(typst::text::TextElem::size).0, 11.0);
            let hang_pt = match heading.hanging_indent.get(chain) {
                typst::foundations::Smart::Custom(len) => {
                    Self::resolve_length_pt(len, base_font_pt).max(0.0)
                }
                typst::foundations::Smart::Auto => 0.0,
            };
            (
                heading.resolve_level(chain).get(),
                heading.outlined.get(chain),
                ha,
                hang_pt,
            )
        };
        let eff_inherited_align = if style_align != HAlignIr::Left {
            style_align
        } else {
            inherited_align
        };
        let (box_style, content_nodes) = Self::extract_heading_box_style_and_nodes(children);
        let inferred = self
            .infer_node_halign(&content_nodes)
            .unwrap_or(eff_inherited_align);
        let align = if inferred == HAlignIr::Left && eff_inherited_align != HAlignIr::Left {
            eff_inherited_align
        } else {
            inferred
        };
        let bookmark = self.anchors.bookmarks.get(&loc).cloned();
        let (numbering, numbering_runs, content) =
            self.extract_heading_numbering_and_body(heading, Some(loc), &content_nodes);
        if Self::has_leading_pagebreak(children)
            && !blocks.is_empty()
            && !matches!(blocks.last(), Some(BlockNode::PageBreak))
        {
            blocks.push(BlockNode::PageBreak);
        }
        let id = self.alloc_node_with_fragments(
            heading.span(),
            Some(loc),
            Some(SemanticRoleIr::Heading {
                level,
                numbering: numbering.clone(),
                outlined,
                bookmark: bookmark.clone(),
            }),
            children,
        );
        let heading_font_pt = ir::dominant_inline_font_size_pt(&content, 14.0).max(6.0);
        if let Some(mut pl) = self.collect_paragraph_line_metrics(id, &content_nodes, heading_font_pt) {
            if pl.uniform_baseline_step_pt.is_none() {
                let chain = self.scoped_style_chain(Some(loc));
                let lead_pt = Self::resolve_length_pt(
                    chain.get(typst::model::ParElem::leading),
                    heading_font_pt,
                );
                pl.uniform_baseline_step_pt =
                    Self::explicit_text_edge_line_step_pt(chain, heading_font_pt, lead_pt);
            }
            self.layout
                .reference_layout
                .entry(id)
                .or_default()
                .paragraph_lines = Some(pl);
        }
        self.report.headings_count += 1;
        blocks.push(BlockNode::Heading {
            id,
            level,
            numbering,
            numbering_runs,
            content,
            bookmark,
            align,
            left_indent_pt: 0.0,
            hanging_indent_pt,
            box_style,
        });
    }

    /// Inspect a heading's realized subtree for post-`show` container background/borders
    /// (`#show heading: it => block(fill: ..., stroke: ...)[#it.body]`), returning the
    /// extracted [`ContainerStyleIr`] and the clean inner content nodes without background shapes.
    fn extract_heading_box_style_and_nodes(
        children: &[TreeNode],
    ) -> (Option<ContainerStyleIr>, Vec<TreeNode>) {
        let mut target = children;
        let mut frame_w = 0.0_f64;
        let mut frame_h = 0.0_f64;
        while target.len() == 1 {
            match &target[0] {
                TreeNode::Group {
                    group,
                    children: gchildren,
                    ..
                } => {
                    frame_w = group.frame.size().x.to_pt();
                    frame_h = group.frame.size().y.to_pt();
                    target = gchildren;
                }
                TreeNode::Element {
                    elem,
                    children: echildren,
                    ..
                } if elem.is::<BlockElem>() || elem.is::<BoxElem>() => {
                    target = echildren;
                }
                _ => break,
            }
        }

        let mut bg_shapes = Vec::new();
        let mut content_nodes = Vec::new();
        for child in target {
            match child {
                TreeNode::Shape { shape, pos, .. } => {
                    bg_shapes.push((*pos, shape.clone()));
                }
                TreeNode::Element {
                    elem,
                    children: achildren,
                    pos,
                    ..
                } if elem.is::<ArtifactElem>() => {
                    for ac in achildren {
                        if let TreeNode::Shape {
                            shape, pos: spos, ..
                        } = ac
                        {
                            bg_shapes.push((*pos + *spos, shape.clone()));
                        }
                    }
                }
                other => content_nodes.push(other.clone()),
            }
        }

        if bg_shapes.is_empty() || content_nodes.is_empty() {
            return (None, children.to_vec());
        }

        let mut max_w_pt = frame_w;
        let mut max_h_pt = frame_h;
        let mut main_fill = None;
        let mut stroke = None;
        let mut top_border: Option<StrokeIr> = None;
        let mut bottom_border: Option<StrokeIr> = None;
        let mut left_border: Option<StrokeIr> = None;
        let mut right_border: Option<StrokeIr> = None;
        let min_shape_x = bg_shapes
            .iter()
            .map(|(p, _)| p.x.to_pt())
            .reduce(f64::min)
            .unwrap_or(0.0);

        for (spos, s) in &bg_shapes {
            let b = s.geometry.bbox(None);
            let sw = b.size().x.to_pt().abs();
            let sh = b.size().y.to_pt().abs();
            max_w_pt = max_w_pt.max(sw);
            max_h_pt = max_h_pt.max(sh);
            if sw > 12.0 && sh > 6.0 {
                if main_fill.is_none()
                    && let Some(f) = s.fill.as_ref().and_then(paint_to_hex)
                {
                    main_fill = Some(f);
                }
                if stroke.is_none() {
                    stroke = s.stroke.as_ref().map(Self::fixed_stroke_to_ir);
                }
            } else if sw > 12.0 && sh <= 6.0 {
                let border_stroke = s
                    .stroke
                    .as_ref()
                    .map(Self::fixed_stroke_to_ir)
                    .or_else(|| {
                        s.fill.as_ref().and_then(paint_to_hex).map(|c| StrokeIr {
                            color: c,
                            thickness_pt: sh.max(0.5),
                            dash: DashPatternIr::Solid,
                            ..Default::default()
                        })
                    });
                if let Some(st) = border_stroke {
                    let sy = spos.y.to_pt() + b.min.y.to_pt();
                    if sy <= 3.0 {
                        top_border = Some(st);
                    } else {
                        bottom_border = Some(st);
                    }
                }
            } else if (0.3..=12.0).contains(&sw) && sh > 6.0 {
                let border_stroke = s
                    .stroke
                    .as_ref()
                    .map(Self::fixed_stroke_to_ir)
                    .or_else(|| {
                        s.fill.as_ref().and_then(paint_to_hex).map(|c| StrokeIr {
                            color: c,
                            thickness_pt: sw.max(0.5),
                            dash: DashPatternIr::Solid,
                            ..Default::default()
                        })
                    });
                if let Some(st) = border_stroke {
                    if (spos.x.to_pt() - min_shape_x).abs() <= 4.0 {
                        left_border = Some(st);
                    } else {
                        right_border = Some(st);
                    }
                }
            }
        }

        let has_partial = top_border.is_some()
            || bottom_border.is_some()
            || left_border.is_some()
            || right_border.is_some();
        if main_fill.is_none() && stroke.is_none() && !has_partial {
            return (None, children.to_vec());
        }

        let has_sides = main_fill.is_some()
            || stroke.is_some()
            || left_border.is_some()
            || right_border.is_some();

        let borders = if has_partial && stroke.is_none() {
            BordersIr {
                top: top_border,
                bottom: bottom_border,
                left: left_border,
                right: right_border,
            }
        } else {
            BordersIr {
                top: top_border.or_else(|| stroke.clone()),
                bottom: bottom_border.or_else(|| stroke.clone()),
                left: left_border.or_else(|| stroke.clone()),
                right: right_border.or_else(|| stroke.clone()),
            }
        };

        let mut line_starts = Vec::new();
        Self::collect_line_left_edges(&content_nodes, Point::zero(), &mut line_starts);
        let h_pad = if has_sides {
            line_starts
                .iter()
                .map(|(_, lx)| if min_shape_x > 10.0 { *lx - min_shape_x } else { *lx })
                .filter(|&lx| lx >= 2.0)
                .reduce(f64::min)
                .map(|lx| lx.clamp(4.0, 24.0))
                .unwrap_or(6.0)
        } else {
            0.0
        };
        let v_pad = if has_sides { h_pad.clamp(4.0, 12.0) } else { 2.0 };
        let inset = SidesPtIr {
            top: if has_sides || borders.top.is_some() { v_pad } else { 0.0 },
            bottom: if has_sides || borders.bottom.is_some() { v_pad } else { 0.0 },
            left: h_pad,
            right: h_pad,
        };

        let corner_radius_pt = bg_shapes.iter().find_map(|(_, s)| {
            if let Geometry::Curve(curve) = &s.geometry
                && let Some(CurveItem::Move(p)) = curve.0.first()
            {
                let rx = p.x.to_pt();
                let ry = p.y.to_pt();
                if rx > 0.5 && ry.abs() < 0.5 && rx <= max_w_pt.max(20.0) * 0.5 {
                    return Some(rx);
                } else if ry > 0.5 && rx.abs() < 0.5 && ry <= max_h_pt.max(20.0) * 0.5 {
                    return Some(ry);
                }
            }
            None
        });

        (
            Some(ContainerStyleIr {
                fill: main_fill,
                borders,
                corner_radius_pt,
                inset,
            }),
            content_nodes,
        )
    }

    // =========================================================================
    // Headings, Lists, Enums, Terms
    // =========================================================================
    pub(crate) fn extract_heading_numbering_and_body(
        &mut self,
        heading: &Packed<HeadingElem>,
        loc_opt: Option<Location>,
        children: &[TreeNode],
    ) -> (Option<String>, Vec<TextRunIr>, Vec<InlineNode>) {
        // The shaped text already reflects the default heading weight, show
        // rules and any explicit per-run weight overrides.
        let mut all_inlines = self.extract_inlines_flat_with_bold(children, false);
        let chain = self.scoped_style_chain(loc_opt);
        if heading.numbering.get_ref(chain).is_none() {
            return (None, Vec::new(), all_inlines);
        }

        // Propagate resolved non-black `TextElem::fill` onto uncolored runs while keeping the
        // structured `BlockNode::Heading.numbering` prefix intact (downstream `HeadingConstruct`
        // inherits the heading body's color for `prefix_run`). Only keep the prefix inline when
        // the prefix itself carries a distinct explicit color from the heading body.
        let heading_fill_color = paint_to_hex(chain.get_ref(typst::text::TextElem::fill))
            .filter(|c| c != "000000");
        let inline_color = all_inlines.iter().find_map(|inl| match inl {
            InlineNode::Text(r) => r.color.as_deref().filter(|&c| c != "000000").map(str::to_string),
            _ => None,
        });
        let effective_color = heading_fill_color.or(inline_color);
        if let Some(color_hex) = effective_color {
            for inl in &mut all_inlines {
                if let InlineNode::Text(r) = inl
                    && r.color.is_none()
                {
                    r.color = Some(color_hex.clone());
                }
            }
        }

        let prefix_color = all_inlines.iter().find_map(|inl| match inl {
            InlineNode::Text(r) if !r.text.trim().is_empty() => r.color.as_deref(),
            _ => None,
        });

        // First check synthesized `heading.numbers` if populated by Typst synthesis.
        if let Some(ref synth_eco) = heading.numbers {
            let synth_num = synth_eco.trim();
            if !synth_num.is_empty() {
                if let Some((prefix_runs, stripped)) =
                    Self::strip_leading_prefix_from_inlines(&all_inlines, synth_num)
                {
                    let body_color = stripped.iter().find_map(|inl| match inl {
                        InlineNode::Text(r) if !r.text.trim().is_empty() => r.color.as_deref(),
                        _ => None,
                    });
                    if !stripped.is_empty() && (prefix_color.is_none() || prefix_color == body_color)
                    {
                        return (Some(synth_num.to_string()), prefix_runs, stripped);
                    }
                }
            }
        }

        // Fallback: look for the first `HorizontalSpace` (or space run after numbering text).
        for (idx, inline) in all_inlines.iter().enumerate() {
            if matches!(inline, InlineNode::HorizontalSpace { .. }) && idx > 0 {
                let prefix_str = Self::inlines_to_plain_text(&all_inlines[..idx])
                    .trim()
                    .to_string();
                let body_inlines = all_inlines[idx + 1..].to_vec();
                let body_color = body_inlines.iter().find_map(|inl| match inl {
                    InlineNode::Text(r) if !r.text.trim().is_empty() => r.color.as_deref(),
                    _ => None,
                });
                if !prefix_str.is_empty()
                    && !body_inlines.is_empty()
                    && (prefix_color.is_none() || prefix_color == body_color)
                {
                    let runs = all_inlines[..idx].iter().filter_map(|node| match node {
                        InlineNode::Text(run) => Some(run.clone()),
                        _ => None,
                    }).collect();
                    return (Some(prefix_str), runs, body_inlines);
                }
            }
        }

        (None, Vec::new(), all_inlines)
    }

    pub(crate) fn strip_leading_prefix_from_inlines(
        inlines: &[InlineNode],
        prefix: &str,
    ) -> Option<(Vec<TextRunIr>, Vec<InlineNode>)> {
        let mut rem_prefix = prefix;
        let mut prefix_runs = Vec::new();
        let mut out = Vec::new();
        let mut prefix_done = false;

        for inline in inlines {
            if prefix_done {
                if out.is_empty() && matches!(inline, InlineNode::HorizontalSpace { .. }) {
                    continue;
                }
                if out.is_empty() {
                    if let InlineNode::Text(r) = inline {
                        let trimmed = r.text.trim_start();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if trimmed.len() != r.text.len() {
                            let mut nr = r.clone();
                            nr.text = trimmed.to_string();
                            out.push(InlineNode::Text(nr));
                            continue;
                        }
                    }
                }
                out.push(inline.clone());
                continue;
            }

            match inline {
                InlineNode::Text(r) => {
                    let t = r.text.as_str();
                    if let Some(rest_run) = t.strip_prefix(rem_prefix) {
                        prefix_runs.push(TextRunIr { text: rem_prefix.to_owned(), ..r.clone() });
                        rem_prefix = "";
                        prefix_done = true;
                        let trimmed_rest = rest_run.trim_start();
                        if !trimmed_rest.is_empty() {
                            let mut nr = r.clone();
                            nr.text = trimmed_rest.to_string();
                            out.push(InlineNode::Text(nr));
                        }
                    } else if let Some(rest_pref) = rem_prefix.strip_prefix(t) {
                        prefix_runs.push(r.clone());
                        rem_prefix = rest_pref;
                        if rem_prefix.is_empty() {
                            prefix_done = true;
                        }
                    } else {
                        return None;
                    }
                }
                InlineNode::HorizontalSpace { .. } if rem_prefix.is_empty() => {
                    prefix_done = true;
                }
                _ => return None,
            }
        }

        prefix_done.then_some((prefix_runs, out))
    }

    fn has_leading_pagebreak(nodes: &[TreeNode]) -> bool {
        fn scan(nodes: &[TreeNode]) -> ControlFlow<bool> {
            for node in nodes {
                match node {
                    TreeNode::Text { text, .. } => {
                        if !text.text.trim().is_empty() {
                            return ControlFlow::Break(false);
                        }
                    }
                    TreeNode::Image { .. } | TreeNode::Shape { .. } => {
                        return ControlFlow::Break(false);
                    }
                    TreeNode::Group { children, .. } => {
                        scan(children)?;
                    }
                    TreeNode::Element { elem, children, .. } => {
                        if elem.is::<PagebreakElem>() {
                            return ControlFlow::Break(true);
                        }
                        if ExtractorContext::is_page_furniture_elem(elem) || elem.is::<HideElem>() {
                            continue;
                        }
                        scan(children)?;
                    }
                    TreeNode::Link { .. } => {}
                }
            }
            ControlFlow::Continue(())
        }
        matches!(scan(nodes), ControlFlow::Break(true))
    }
}

#[cfg(test)]
mod tests {
    use compiler::{CompiledTypstDocument, TypstWorld};
    use ir::BlockNode;

    use crate::extract_document_ir;

    #[test]
    fn stacked_show_heading_with_leading_pagebreak_preserves_pagebreak_before_second_h1() {
        let src = r#"
#set page(paper: "a4", margin: 72pt)
#show heading.where(level: 1): it => {
  if query(heading.where(level: 1).before(here())).len() > 1 {
    pagebreak()
    it
  } else {
    it
  }
}
#show heading.where(level: 1): it => {
  set align(center)
  v(0.5pt)
  it
}
= 摘 要
中文摘要内容。
#v(18pt)
关键词：测试

#heading(outlined: false)[Abstract]
English abstract content.
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = CompiledTypstDocument::compile(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);

        let heading_indices: Vec<usize> = doc
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(i, b)| matches!(b, BlockNode::Heading { level: 1, .. }).then_some(i))
            .collect();
        assert_eq!(
            heading_indices.len(),
            2,
            "expected 2 H1 headings, got {:?}",
            doc.blocks
        );
        let second_h1_idx = heading_indices[1];
        assert!(
            second_h1_idx > 0 && matches!(doc.blocks[second_h1_idx - 1], BlockNode::PageBreak),
            "expected BlockNode::PageBreak immediately before second H1 (Abstract), got {:?}",
            &doc.blocks[..=second_h1_idx]
        );
    }
}
